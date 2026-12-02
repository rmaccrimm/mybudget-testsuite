//! SPEC 7.9: moving a category to a place in its group with `position`, and the parts of
//! 7.6 that go with it (a category moved by `group_id` goes to the end of the new group, or
//! to `position` there; a payment category moves only within Credit Card Payments). The
//! example under 7.9 is Bills and Housing.

use mybudget_testsuite::*;

fn category_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/categories/{id}")
}

/// The ids the example under 7.9 uses.
struct Example {
    plan: String,
    bills: String,
    housing: String,
    rent: String,
    power: String,
    water: String,
    mortgage: String,
}

/// A plan in which Bills holds Rent, Power and Water, in that order, and Housing holds
/// Mortgage.
fn example(server: &Server) -> Example {
    let plan = server.plan_id("Household");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let housing = id_of(&server.create_group(&plan, "Housing"));
    let rent = id_of(&server.create_category(&plan, &bills, "Rent"));
    let power = id_of(&server.create_category(&plan, &bills, "Power"));
    let water = id_of(&server.create_category(&plan, &bills, "Water"));
    let mortgage = id_of(&server.create_category(&plan, &housing, "Mortgage"));
    Example {
        plan,
        bills,
        housing,
        rent,
        power,
        water,
        mortgage,
    }
}

/// Asserts that a `PATCH` of `category` with `body` returns 400 and changes no order
/// (SPEC 3.11).
fn assert_refused(server: &Server, plan: &str, category: &str, body: &Value) {
    let before = layout(server, plan);
    let res = server.patch(&category_url(plan, category), body);
    assert_error(&res, 400, &format!("PATCH {body}"));
    assert_eq!(
        layout(server, plan),
        before,
        "PATCH {body} changed the order though it failed"
    );
}

// ---- 7.9: places within a group ----

#[test]
fn spec_7_9_moves_a_category_to_the_place_matching_example() {
    let server = Server::start();
    let e = example(&server);
    let res = server.patch(&category_url(&e.plan, &e.water), &json!({"position": 0}));
    assert_status(&res, 200, "PATCH Water to position 0");
    assert_matches(
        &res.json(),
        &json!({"id": e.water, "group_id": e.bills, "name": "Water", "hidden": false,
                "note": null, "payment_account_id": null}),
        "PATCH response",
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power]
    );
    assert_eq!(category_ids(&server, &e.plan, &e.housing), [&*e.mortgage]);

    let res = server.patch(
        &category_url(&e.plan, &e.rent),
        &json!({"group_id": e.housing, "position": 0}),
    );
    assert_status(&res, 200, "PATCH Rent to Housing at position 0");
    assert_matches(
        &res.json(),
        &json!({"id": e.rent, "group_id": e.housing, "name": "Rent", "hidden": false,
                "note": null, "payment_account_id": null}),
        "PATCH response",
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.power]
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.housing),
        [&*e.rent, &*e.mortgage]
    );

    // Bills has one other category besides Power, so Power's place is 0 or 1.
    assert_error(
        &server.patch(&category_url(&e.plan, &e.power), &json!({"position": 2})),
        400,
        "PATCH Power to position 2",
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.power],
        "a refused PATCH moved Power"
    );
}

#[test]
fn spec_7_9_places_count_from_zero_and_the_last_place_follows_the_others() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let [a, b, c, d] =
        ["A", "B", "C", "D"].map(|name| id_of(&server.create_category(&plan, &bills, name)));
    let steps = [
        (&a, 3, [&*b, &*c, &*d, &*a]),
        (&b, 1, [&*c, &*b, &*d, &*a]),
        (&d, 0, [&*d, &*c, &*b, &*a]),
        (&c, 3, [&*d, &*b, &*a, &*c]),
    ];
    for (id, position, want) in steps {
        server.patch_ok(&category_url(&plan, id), &json!({"position": position}));
        assert_eq!(
            category_ids(&server, &plan, &bills),
            want,
            "after moving {id} to position {position}"
        );
    }
}

#[test]
fn spec_7_9_places_run_from_zero_to_the_number_of_other_categories() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let a = id_of(&server.create_category(&plan, &bills, "A"));
    let b = id_of(&server.create_category(&plan, &bills, "B"));
    let c = id_of(&server.create_category(&plan, &bills, "C"));
    // A has two other categories, so its places are 0, 1 and 2.
    assert_refused(&server, &plan, &a, &json!({"position": 3}));
    server.patch_ok(&category_url(&plan, &a), &json!({"position": 2}));
    assert_eq!(category_ids(&server, &plan, &bills), [&*b, &*c, &*a]);
    server.patch_ok(&category_url(&plan, &a), &json!({"position": 0}));
    assert_eq!(category_ids(&server, &plan, &bills), [&*a, &*b, &*c]);

    // A group with one category has one place, 0.
    let lone_group = id_of(&server.create_group(&plan, "Lone"));
    let lone = id_of(&server.create_category(&plan, &lone_group, "Only"));
    assert_refused(&server, &plan, &lone, &json!({"position": 1}));
    server.patch_ok(&category_url(&plan, &lone), &json!({"position": 0}));
    assert_eq!(category_ids(&server, &plan, &lone_group), [&*lone]);
}

#[test]
fn spec_7_9_rejects_positions_that_are_not_integers_in_range() {
    let server = Server::start();
    let e = example(&server);
    // Water has two other categories in Bills: 0, 1 and 2 are the only valid places.
    for body in [
        r#"{"position": -1}"#,
        r#"{"position": 3}"#,
        r#"{"position": 100000000000000000000}"#,
        r#"{"position": null}"#,
        r#"{"position": "1"}"#,
        r#"{"position": true}"#,
        r#"{"position": [1]}"#,
        r#"{"position": {}}"#,
        r#"{"position": 1.0}"#,
        r#"{"position": 1.5}"#,
        r#"{"position": 1e0}"#,
        r#"{"position": 1E0}"#,
        r#"{"position": -1.0}"#,
    ] {
        let before = layout(&server, &e.plan);
        let res = server.request_raw("PATCH", &category_url(&e.plan, &e.water), body);
        assert_error(&res, 400, &format!("PATCH {body}"));
        assert_eq!(
            layout(&server, &e.plan),
            before,
            "PATCH {body} changed the order though it failed"
        );
    }
}

#[test]
fn spec_7_9_negative_zero_is_the_first_place() {
    let server = Server::start();
    let e = example(&server);
    let res = server.request_raw(
        "PATCH",
        &category_url(&e.plan, &e.water),
        r#"{"position": -0}"#,
    );
    assert_status(&res, 200, "PATCH Water to position -0");
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power]
    );
}

#[test]
fn spec_7_9_a_place_equal_to_the_current_one_changes_nothing() {
    let server = Server::start();
    let e = example(&server);
    // A real move first, so that the PATCHes below are at places the categories already hold.
    server.patch_ok(&category_url(&e.plan, &e.power), &json!({"position": 0}));
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.power, &*e.rent, &*e.water]
    );
    let before = layout(&server, &e.plan);
    assert_status(
        &server.patch(&category_url(&e.plan, &e.power), &json!({"position": 0})),
        200,
        "PATCH Power to its own place",
    );
    assert_status(
        &server.patch(
            &category_url(&e.plan, &e.power),
            &json!({"group_id": e.bills, "position": 0}),
        ),
        200,
        "PATCH Power to its own place and group",
    );
    assert_status(
        &server.patch(&category_url(&e.plan, &e.rent), &json!({"position": 1})),
        200,
        "PATCH Rent to its own place",
    );
    assert_eq!(layout(&server, &e.plan), before);
}

#[test]
fn spec_7_9_own_group_id_with_position_moves_within_the_group() {
    let server = Server::start();
    let e = example(&server);
    server.patch_ok(
        &category_url(&e.plan, &e.water),
        &json!({"group_id": e.bills, "position": 0}),
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power]
    );
    assert_eq!(category_ids(&server, &e.plan, &e.housing), [&*e.mortgage]);
}

#[test]
fn spec_7_9_position_applies_with_other_fields_in_the_same_patch() {
    let server = Server::start();
    let e = example(&server);
    let res = server.patch(
        &category_url(&e.plan, &e.water),
        &json!({"name": "Water bill", "note": "quarterly", "position": 0}),
    );
    assert_status(&res, 200, "PATCH name, note and position");
    assert_matches(
        &res.json(),
        &json!({"id": e.water, "group_id": e.bills, "name": "Water bill",
                "note": "quarterly", "hidden": false}),
        "PATCH response",
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power]
    );
}

#[test]
fn spec_7_9_a_refused_position_changes_none_of_the_patch() {
    let server = Server::start();
    let e = example(&server);
    let before = server.get_json(&category_url(&e.plan, &e.rent));
    assert_error(
        &server.patch(
            &category_url(&e.plan, &e.rent),
            &json!({"group_id": e.housing, "name": "Rent 2", "position": 5}),
        ),
        400,
        "PATCH to Housing at position 5",
    );
    assert_eq!(server.get_json(&category_url(&e.plan, &e.rent)), before);
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.rent, &*e.power, &*e.water]
    );
    assert_eq!(category_ids(&server, &e.plan, &e.housing), [&*e.mortgage]);
}

#[test]
fn spec_7_9_hidden_categories_count_as_places() {
    let server = Server::start();
    let e = example(&server);
    server.patch_ok(&category_url(&e.plan, &e.rent), &json!({"hidden": true}));
    server.patch_ok(&category_url(&e.plan, &e.water), &json!({"hidden": true}));
    // Power's other categories in Bills are two hidden ones, so place 2 is valid.
    server.patch_ok(&category_url(&e.plan, &e.power), &json!({"position": 2}));
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.rent, &*e.water, &*e.power]
    );
    server.patch_ok(&category_url(&e.plan, &e.water), &json!({"position": 0}));
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power]
    );
    // Housing holds Mortgage only, so the hidden Water can go to place 1 there.
    let moved = server.patch_ok(
        &category_url(&e.plan, &e.water),
        &json!({"group_id": e.housing, "position": 1}),
    );
    assert_eq!(moved["hidden"], true, "moving a hidden category unhid it");
    assert_eq!(
        category_ids(&server, &e.plan, &e.housing),
        [&*e.mortgage, &*e.water]
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.rent, &*e.power]
    );
}

#[test]
fn spec_7_9_category_objects_have_no_position_field() {
    let server = Server::start();
    let e = example(&server);
    let created = server.create_category(&e.plan, &e.bills, "Gas");
    assert_no_position_field(&created, "POST category");
    let patched = server.patch_ok(&category_url(&e.plan, &e.rent), &json!({"position": 1}));
    assert_no_position_field(&patched, "PATCH category");
    assert_no_position_field(
        &server.get_json(&category_url(&e.plan, &e.water)),
        "GET category",
    );
    for group in server.groups(&e.plan) {
        for category in group["categories"].as_array().unwrap() {
            assert_no_position_field(category, "a category in GET categories");
        }
    }
}

#[test]
fn spec_7_9_payment_categories_move_within_credit_card_payments() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let amex = server.add_account(&plan, "Amex", "creditCard", -1000);
    let line = server.add_account(&plan, "A line", "lineOfCredit", 0);
    let visa_pay = str_field(&visa, "payment_category_id");
    let amex_pay = str_field(&amex, "payment_category_id");
    let line_pay = str_field(&line, "payment_category_id");
    let ccp = layout(&server, &plan)[0].0.clone();
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*visa_pay, &*amex_pay, &*line_pay]
    );

    server.patch_ok(&category_url(&plan, &line_pay), &json!({"position": 0}));
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*line_pay, &*visa_pay, &*amex_pay]
    );
    server.patch_ok(&category_url(&plan, &visa_pay), &json!({"position": 2}));
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*line_pay, &*amex_pay, &*visa_pay]
    );
    // Visa is already at place 2, the last: nothing changes.
    server.patch_ok(&category_url(&plan, &visa_pay), &json!({"position": 2}));
    assert_eq!(
        category_ids(&server, &plan, &ccp),
        [&*line_pay, &*amex_pay, &*visa_pay]
    );
    // Two other payment categories, so places 0 to 2 only.
    assert_refused(&server, &plan, &visa_pay, &json!({"position": 3}));
    assert_refused(&server, &plan, &line_pay, &json!({"position": -1}));
    assert_eq!(
        server.get_json(&category_url(&plan, &line_pay))["name"],
        "A line",
        "a payment category's name follows its account"
    );
}

// ---- 7.6: a category moved by group_id, with position ----

#[test]
fn spec_7_6_moved_category_goes_to_the_position_it_names() {
    let server = Server::start();
    let e = example(&server);
    server.patch_ok(
        &category_url(&e.plan, &e.rent),
        &json!({"group_id": e.housing, "position": 1}),
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.housing),
        [&*e.mortgage, &*e.rent]
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.power, &*e.water]
    );
    server.patch_ok(
        &category_url(&e.plan, &e.power),
        &json!({"group_id": e.housing, "position": 0}),
    );
    assert_eq!(
        category_ids(&server, &e.plan, &e.housing),
        [&*e.power, &*e.mortgage, &*e.rent]
    );
    assert_eq!(category_ids(&server, &e.plan, &e.bills), [&*e.water]);
}

#[test]
fn spec_7_6_payment_category_refuses_group_id_with_position() {
    let server = Server::start();
    let plan = server.plan_id("Household");
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let visa = server.add_account(&plan, "Visa", "creditCard", 0);
    let visa_pay = str_field(&visa, "payment_category_id");
    let ccp = layout(&server, &plan)[0].0.clone();
    for body in [
        json!({"group_id": bills, "position": 0}),
        json!({"group_id": ccp, "position": 0}),
        json!({"name": "Card", "position": 0}),
    ] {
        assert_refused(&server, &plan, &visa_pay, &body);
    }
}

// ---- 7.5: a new category still joins the end of its group ----

#[test]
fn spec_7_5_a_new_category_joins_the_end_after_moves() {
    let server = Server::start();
    let e = example(&server);
    server.patch_ok(&category_url(&e.plan, &e.water), &json!({"position": 0}));
    let gas = id_of(&server.create_category(&e.plan, &e.bills, "Gas"));
    assert_eq!(
        category_ids(&server, &e.plan, &e.bills),
        [&*e.water, &*e.rent, &*e.power, &*gas]
    );
}
