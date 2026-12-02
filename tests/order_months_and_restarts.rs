//! SPEC 11.6 (a month lists its categories in the order of 7.1), and, for the orders that
//! 7.9 and 7.10 set: 15.5 (they survive kills), 15.8 (they hold in every schema version,
//! and a move adds no version) and 15.9 (migrating down and back up keeps them).

use mybudget_testsuite::*;

/// The ids `create_plan` makes.
struct Plan {
    id: String,
    amex: String,
    bills: String,
    housing: String,
    fun: String,
    rent: String,
    water: String,
    mortgage: String,
}

/// The layout (by names) before any move: Visa then Amex in Credit Card Payments, Rent,
/// Power and Water in Bills, Mortgage in Housing, and nothing in Fun.
const INITIAL: &[(&str, &[&str])] = &[
    ("Credit Card Payments", &["Visa", "Amex"]),
    ("Bills", &["Rent", "Power", "Water"]),
    ("Housing", &["Mortgage"]),
    ("Fun", &[]),
];

/// The layout (by names) after `apply_moves`.
const MOVED: &[(&str, &[&str])] = &[
    ("Credit Card Payments", &["Amex", "Visa"]),
    ("Fun", &[]),
    ("Housing", &["Mortgage", "Rent"]),
    ("Bills", &["Water", "Power"]),
];

/// `want` as the (group name, category names) pairs `layout_names` returns.
fn named(want: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    want.iter()
        .map(|(group, categories)| {
            (
                group.to_string(),
                categories.iter().map(|c| c.to_string()).collect(),
            )
        })
        .collect()
}

fn categories_url(plan: &str) -> String {
    format!("/plans/{plan}/categories")
}

fn category_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/categories/{id}")
}

fn group_url(plan: &str, id: &str) -> String {
    format!("/plans/{plan}/category_groups/{id}")
}

/// A plan named Household with Checking, the credit cards Visa and Amex, and the groups
/// Bills, Housing and Fun, created in that order, with categories as `INITIAL` gives. Power
/// has a transaction and an assignment in October 2026. Nothing has been moved.
fn create_plan(s: &Server) -> Plan {
    let id = s.plan_id("Household");
    let checking = id_of(&s.add_account(&id, "Checking", "checking", 1000000));
    s.add_account(&id, "Visa", "creditCard", 0);
    let amex = str_field(
        &s.add_account(&id, "Amex", "creditCard", -1000),
        "payment_category_id",
    );
    let bills = id_of(&s.create_group(&id, "Bills"));
    let housing = id_of(&s.create_group(&id, "Housing"));
    let fun = id_of(&s.create_group(&id, "Fun"));
    let rent = id_of(&s.create_category(&id, &bills, "Rent"));
    let power = id_of(&s.create_category(&id, &bills, "Power"));
    let water = id_of(&s.create_category(&id, &bills, "Water"));
    let mortgage = id_of(&s.create_category(&id, &housing, "Mortgage"));
    s.create_transaction(
        &id,
        &json!({"account_id": checking, "date": "2026-10-05", "amount": -20000,
                "category_id": power}),
    );
    s.assign(&id, "2026-10", &power, 50000);
    Plan {
        id,
        amex,
        bills,
        housing,
        fun,
        rent,
        water,
        mortgage,
    }
}

/// The five moves of 7.9 and 7.10 that take `create_plan`'s order to `MOVED`: Water to
/// place 0 in Bills; Rent to place 1 in Housing; Fun to place 0 among the own groups; Amex
/// to place 0 in Credit Card Payments; Bills to place 2.
fn apply_moves(s: &Server, p: &Plan) {
    s.patch_ok(&category_url(&p.id, &p.water), &json!({"position": 0}));
    s.patch_ok(
        &category_url(&p.id, &p.rent),
        &json!({"group_id": p.housing, "position": 1}),
    );
    s.patch_ok(&group_url(&p.id, &p.fun), &json!({"position": 0}));
    s.patch_ok(&category_url(&p.id, &p.amex), &json!({"position": 0}));
    s.patch_ok(&group_url(&p.id, &p.bills), &json!({"position": 2}));
}

/// Kills the server and starts it again, then asserts that `GET categories` is what it was
/// before the kill, and that its order is `want` (SPEC 15.5).
fn kill_and_check(s: &mut Server, plan: &str, want: &[(&str, &[&str])], what: &str) {
    let before = s.get_json(&categories_url(plan));
    s.restart();
    assert_eq!(
        s.get_json(&categories_url(plan)),
        before,
        "{what}: GET categories changed across a kill"
    );
    assert_eq!(
        layout_names(s, plan),
        named(want),
        "{what}: the order after a kill"
    );
}

// ---- 15.5: the orders survive kills ----

#[test]
fn spec_15_5_group_and_category_orders_survive_a_kill_after_each_move() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let p = create_plan(&s);
    kill_and_check(&mut s, &p.id, INITIAL, "the new plan");

    s.patch_ok(&category_url(&p.id, &p.water), &json!({"position": 0}));
    kill_and_check(
        &mut s,
        &p.id,
        &[
            ("Credit Card Payments", &["Visa", "Amex"]),
            ("Bills", &["Water", "Rent", "Power"]),
            ("Housing", &["Mortgage"]),
            ("Fun", &[]),
        ],
        "after Water moved to place 0",
    );

    s.patch_ok(
        &category_url(&p.id, &p.rent),
        &json!({"group_id": p.housing, "position": 1}),
    );
    kill_and_check(
        &mut s,
        &p.id,
        &[
            ("Credit Card Payments", &["Visa", "Amex"]),
            ("Bills", &["Water", "Power"]),
            ("Housing", &["Mortgage", "Rent"]),
            ("Fun", &[]),
        ],
        "after Rent moved to Housing's place 1",
    );

    s.patch_ok(&group_url(&p.id, &p.fun), &json!({"position": 0}));
    kill_and_check(
        &mut s,
        &p.id,
        &[
            ("Credit Card Payments", &["Visa", "Amex"]),
            ("Fun", &[]),
            ("Bills", &["Water", "Power"]),
            ("Housing", &["Mortgage", "Rent"]),
        ],
        "after Fun moved to place 0",
    );

    s.patch_ok(&category_url(&p.id, &p.amex), &json!({"position": 0}));
    kill_and_check(
        &mut s,
        &p.id,
        &[
            ("Credit Card Payments", &["Amex", "Visa"]),
            ("Fun", &[]),
            ("Bills", &["Water", "Power"]),
            ("Housing", &["Mortgage", "Rent"]),
        ],
        "after Amex's payment category moved to place 0",
    );

    s.patch_ok(&group_url(&p.id, &p.bills), &json!({"position": 2}));
    kill_and_check(&mut s, &p.id, MOVED, "after Bills moved to place 2");

    // Groups and categories added after the kills go last, and the moved orders stay.
    s.create_group(&p.id, "Late");
    s.create_category(&p.id, &p.housing, "Gas");
    kill_and_check(
        &mut s,
        &p.id,
        &[
            ("Credit Card Payments", &["Amex", "Visa"]),
            ("Fun", &[]),
            ("Housing", &["Mortgage", "Rent", "Gas"]),
            ("Bills", &["Water", "Power"]),
            ("Late", &[]),
        ],
        "after a group and a category were added",
    );
}

// ---- 15.8 and 15.9: the orders hold in every schema version, and migrating keeps them ----

#[test]
fn spec_15_8_group_and_category_orders_hold_in_every_schema_version() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let p = create_plan(&s);
    apply_moves(&s, &p);
    let before = s.get_json(&categories_url(&p.id));
    s.kill();
    let file = dir.file("Household.sqlite");
    // Each step migrates the file to that version. Serving it again upgrades it to the
    // latest version (15.8), and the orders must come through every step unchanged.
    for version in ["1", "2", "3", LATEST] {
        migrate(&file, version).assert_succeeded(&format!("migrate to version {version}"));
        assert_eq!(
            user_version(&file),
            version.parse::<i64>().unwrap(),
            "migrate to {version} left another version"
        );
        let served = dir.start();
        assert_eq!(
            served.get_json(&categories_url(&p.id)),
            before,
            "after migrating to version {version} and serving the file"
        );
        assert_eq!(layout_names(&served, &p.id), named(MOVED));
    }
}

#[test]
fn spec_15_9_migrating_down_and_back_up_keeps_the_orders() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let p = create_plan(&s);
    apply_moves(&s, &p);
    let before = s.get_json(&categories_url(&p.id));
    s.kill();
    let file = dir.file("Household.sqlite");
    migrate(&file, "1").assert_succeeded("migrate down to version 1");
    migrate(&file, LATEST).assert_succeeded("migrate back up");
    let served = dir.start();
    assert_eq!(served.get_json(&categories_url(&p.id)), before);
    assert_eq!(layout_names(&served, &p.id), named(MOVED));
}

#[test]
fn spec_15_8_moving_categories_and_groups_adds_no_schema_version() {
    let dir = DataDir::new();
    let s = dir.start();
    let p = create_plan(&s);
    let file = dir.file("Household.sqlite");
    assert_eq!(user_version(&file), LATEST_VERSION, "a new plan's file");
    apply_moves(&s, &p);
    assert_eq!(
        user_version(&file),
        LATEST_VERSION,
        "a plan's file after moving categories and groups"
    );
}

// ---- 11.6: a month lists its categories in the order of 7.1 ----

#[test]
fn spec_11_6_a_month_lists_its_categories_in_the_order_of_7_1() {
    let data = DataDir::new();
    let s = data.start();
    let p = create_plan(&s);
    apply_moves(&s, &p);
    // Hidden categories are listed too (7.8).
    s.patch_ok(&category_url(&p.id, &p.mortgage), &json!({"hidden": true}));
    let names: Vec<String> = layout_names(&s, &p.id)
        .into_iter()
        .flat_map(|(_, categories)| categories)
        .collect();
    assert_eq!(
        names,
        ["Amex", "Visa", "Mortgage", "Rent", "Water", "Power"],
        "GET categories, flattened"
    );
    let ids: Vec<String> = layout(&s, &p.id)
        .into_iter()
        .flat_map(|(_, categories)| categories)
        .collect();
    for month in ["1900-01", "2026-10", "2026-11"] {
        assert_eq!(
            month_category_ids(&s, &p.id, month),
            ids,
            "the categories month {month} lists"
        );
    }
    // The order is the same once the month has money in it, and after a restart.
    s.assign(&p.id, "2026-10", &p.amex, 1000);
    s.assign(&p.id, "2026-10", &p.water, 2000);
    assert_eq!(month_category_ids(&s, &p.id, "2026-10"), ids);
    let mut s = s;
    s.restart();
    assert_eq!(month_category_ids(&s, &p.id, "2026-10"), ids);
}
