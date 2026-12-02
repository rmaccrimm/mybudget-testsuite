//! SPEC 7.10: moving a category group with `position` among the plan's own groups, and the
//! parts of 7.4 and 7.1 that go with it: the internal group stays first, a group's
//! categories move with it in their order, and a new group goes last.

use mybudget_testsuite::*;

fn group_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/category_groups/{id}")
}

/// The ids of the groups `GET categories` lists, in order.
fn group_order(server: &Server, plan: &str) -> Vec<String> {
    layout(server, plan).into_iter().map(|(id, _)| id).collect()
}

/// The ids of the categories a group object lists, in order.
fn listed(group: &Value) -> Vec<String> {
    ids_of(group["categories"].as_array().unwrap())
}

/// The ids of the example under 7.10 and the internal group's.
struct Groups {
    plan: String,
    internal: String,
    bills: String,
    housing: String,
    fun: String,
}

/// A plan whose own groups are Bills, Housing and Fun, in that order (the example under
/// 7.10).
fn three_groups(server: &Server) -> Groups {
    let plan = server.plan_id("Household");
    let internal = layout(server, &plan)[0].0.clone();
    let bills = id_of(&server.create_group(&plan, "Bills"));
    let housing = id_of(&server.create_group(&plan, "Housing"));
    let fun = id_of(&server.create_group(&plan, "Fun"));
    Groups {
        plan,
        internal,
        bills,
        housing,
        fun,
    }
}

/// Asserts that a `PATCH` of `group` with `body` returns 400 and changes no order
/// (SPEC 3.11).
fn assert_refused(server: &Server, plan: &str, group: &str, body: &Value) {
    let before = layout(server, plan);
    let res = server.patch(&group_url(plan, group), body);
    assert_error(&res, 400, &format!("PATCH {body}"));
    assert_eq!(
        layout(server, plan),
        before,
        "PATCH {body} changed the order though it failed"
    );
}

#[test]
fn spec_7_10_moves_a_group_to_the_place_matching_example() {
    let server = Server::start();
    let g = three_groups(&server);
    let res = server.patch(&group_url(&g.plan, &g.fun), &json!({"position": 0}));
    assert_status(&res, 200, "PATCH Fun to position 0");
    assert_matches(
        &res.json(),
        &json!({"id": g.fun, "name": "Fun", "hidden": false, "internal": false, "categories": []}),
        "PATCH response",
    );
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.fun, &*g.bills, &*g.housing]
    );
}

#[test]
fn spec_7_10_places_count_from_zero_right_after_the_internal_group() {
    let server = Server::start();
    let g = three_groups(&server);
    let steps = [
        (2, [&*g.internal, &*g.housing, &*g.fun, &*g.bills]),
        (1, [&*g.internal, &*g.housing, &*g.bills, &*g.fun]),
        (0, [&*g.internal, &*g.bills, &*g.housing, &*g.fun]),
    ];
    for (position, want) in steps {
        server.patch_ok(
            &group_url(&g.plan, &g.bills),
            &json!({"position": position}),
        );
        assert_eq!(
            group_order(&server, &g.plan),
            want,
            "after moving Bills to position {position}"
        );
    }
}

#[test]
fn spec_7_10_places_run_from_zero_to_the_number_of_other_own_groups() {
    let server = Server::start();
    let g = three_groups(&server);
    // Bills has two other own groups: places 0, 1 and 2.
    assert_refused(&server, &g.plan, &g.bills, &json!({"position": 3}));
    server.patch_ok(&group_url(&g.plan, &g.bills), &json!({"position": 2}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.housing, &*g.fun, &*g.bills]
    );

    // A plan with one own group has one place for it, 0.
    let solo = server.plan_id("Solo");
    let solo_internal = layout(&server, &solo)[0].0.clone();
    let only = id_of(&server.create_group(&solo, "Only"));
    assert_refused(&server, &solo, &only, &json!({"position": 1}));
    server.patch_ok(&group_url(&solo, &only), &json!({"position": 0}));
    assert_eq!(group_order(&server, &solo), [&*solo_internal, &*only]);
}

#[test]
fn spec_7_10_hidden_groups_count_as_places() {
    let server = Server::start();
    let g = three_groups(&server);
    server.patch_ok(&group_url(&g.plan, &g.housing), &json!({"hidden": true}));
    // Fun's other own groups are the hidden Housing and Bills, so place 2 is valid.
    server.patch_ok(&group_url(&g.plan, &g.fun), &json!({"position": 2}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.bills, &*g.housing, &*g.fun]
    );
    let moved = server.patch_ok(&group_url(&g.plan, &g.housing), &json!({"position": 0}));
    assert_eq!(moved["hidden"], true, "moving a hidden group unhid it");
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.housing, &*g.bills, &*g.fun]
    );
}

#[test]
fn spec_7_10_a_moved_group_keeps_its_categories_in_their_order() {
    let server = Server::start();
    let g = three_groups(&server);
    let rent = id_of(&server.create_category(&g.plan, &g.bills, "Rent"));
    let power = id_of(&server.create_category(&g.plan, &g.bills, "Power"));
    let water = id_of(&server.create_category(&g.plan, &g.bills, "Water"));
    let mortgage = id_of(&server.create_category(&g.plan, &g.housing, "Mortgage"));
    let res = server.patch(&group_url(&g.plan, &g.bills), &json!({"position": 0}));
    assert_status(&res, 200, "PATCH Bills to position 0");
    assert_eq!(listed(&res.json()), [&*rent, &*power, &*water]);
    assert_eq!(
        listed(&server.get_json(&group_url(&g.plan, &g.bills))),
        [&*rent, &*power, &*water]
    );
    server.patch_ok(&group_url(&g.plan, &g.bills), &json!({"position": 2}));
    assert_eq!(
        layout(&server, &g.plan),
        [
            (g.internal.clone(), vec![]),
            (g.housing.clone(), vec![mortgage.clone()]),
            (g.fun.clone(), vec![]),
            (g.bills.clone(), vec![rent, power, water]),
        ]
    );
}

#[test]
fn spec_7_10_other_groups_keep_their_order() {
    let server = Server::start();
    let g = three_groups(&server);
    let garden = id_of(&server.create_group(&g.plan, "Garden"));
    server.patch_ok(&group_url(&g.plan, &garden), &json!({"position": 0}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*garden, &*g.bills, &*g.housing, &*g.fun]
    );
    // Fun's other own groups are Garden, Bills and Housing: place 2 gives Garden, Bills, Fun,
    // Housing.
    server.patch_ok(&group_url(&g.plan, &g.fun), &json!({"position": 2}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*garden, &*g.bills, &*g.fun, &*g.housing]
    );
    // Bills moves to place 2 among Garden, Fun and Housing: Garden, Fun, Bills, Housing.
    server.patch_ok(&group_url(&g.plan, &g.bills), &json!({"position": 2}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*garden, &*g.fun, &*g.bills, &*g.housing]
    );
}

#[test]
fn spec_7_10_a_place_equal_to_the_current_one_changes_nothing() {
    let server = Server::start();
    let g = three_groups(&server);
    // A real move first, so that the PATCHes below are at places the groups already hold.
    server.patch_ok(&group_url(&g.plan, &g.fun), &json!({"position": 0}));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.fun, &*g.bills, &*g.housing]
    );
    let before = layout(&server, &g.plan);
    server.patch_ok(&group_url(&g.plan, &g.fun), &json!({"position": 0}));
    server.patch_ok(&group_url(&g.plan, &g.bills), &json!({"position": 1}));
    server.patch_ok(&group_url(&g.plan, &g.housing), &json!({"position": 2}));
    assert_eq!(layout(&server, &g.plan), before);
}

#[test]
fn spec_7_10_negative_zero_is_the_first_own_place() {
    let server = Server::start();
    let g = three_groups(&server);
    let res = server.request_raw("PATCH", &group_url(&g.plan, &g.fun), r#"{"position": -0}"#);
    assert_status(&res, 200, "PATCH Fun to position -0");
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.fun, &*g.bills, &*g.housing]
    );
}

#[test]
fn spec_7_10_rejects_positions_that_are_not_integers_in_range() {
    let server = Server::start();
    let g = three_groups(&server);
    // Fun has two other own groups, Bills and Housing: places 0 to 2 are valid.
    for body in [
        r#"{"position": -1}"#,
        r#"{"position": 3}"#,
        r#"{"position": null}"#,
        r#"{"position": "1"}"#,
        r#"{"position": false}"#,
        r#"{"position": [1]}"#,
        r#"{"position": 1.0}"#,
        r#"{"position": 1.5}"#,
        r#"{"position": 1e0}"#,
        r#"{"position": -1.0}"#,
    ] {
        let before = layout(&server, &g.plan);
        let res = server.request_raw("PATCH", &group_url(&g.plan, &g.fun), body);
        assert_error(&res, 400, &format!("PATCH {body}"));
        assert_eq!(
            layout(&server, &g.plan),
            before,
            "PATCH {body} changed the order though it failed"
        );
    }
}

#[test]
fn spec_7_10_a_refused_patch_changes_none_of_its_fields() {
    let server = Server::start();
    let g = three_groups(&server);
    let before = server.get_json(&group_url(&g.plan, &g.fun));
    assert_error(
        &server.patch(
            &group_url(&g.plan, &g.fun),
            &json!({"name": "Leisure", "hidden": true, "position": 9}),
        ),
        400,
        "PATCH name, hidden and position 9",
    );
    assert_eq!(server.get_json(&group_url(&g.plan, &g.fun)), before);
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.bills, &*g.housing, &*g.fun]
    );
}

#[test]
fn spec_7_10_name_hidden_and_position_apply_in_one_patch() {
    let server = Server::start();
    let g = three_groups(&server);
    let patched = server.patch_ok(
        &group_url(&g.plan, &g.fun),
        &json!({"name": "Leisure", "hidden": true, "position": 0}),
    );
    assert_matches(
        &patched,
        &json!({"id": g.fun, "name": "Leisure", "hidden": true, "internal": false}),
        "PATCH response",
    );
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.fun, &*g.bills, &*g.housing]
    );
}

#[test]
fn spec_7_4_internal_group_refuses_a_position() {
    let server = Server::start();
    let g = three_groups(&server);
    for body in [
        json!({"position": 0}),
        json!({"position": 1}),
        json!({"name": "Card", "position": 0}),
        json!({"hidden": false, "position": 0}),
    ] {
        assert_refused(&server, &g.plan, &g.internal, &body);
    }
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.bills, &*g.housing, &*g.fun]
    );
}

#[test]
fn spec_7_1_a_new_group_goes_last_after_a_group_has_moved() {
    let server = Server::start();
    let g = three_groups(&server);
    server.patch_ok(&group_url(&g.plan, &g.fun), &json!({"position": 0}));
    let newest = id_of(&server.create_group(&g.plan, "Newest"));
    assert_eq!(
        group_order(&server, &g.plan),
        [&*g.internal, &*g.fun, &*g.bills, &*g.housing, &*newest]
    );
}
