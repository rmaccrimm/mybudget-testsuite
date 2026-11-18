//! SPEC 3.5: ids are random version 4 UUIDs in lowercase, never reused, and different
//! servers' ids don't collide.

use std::collections::HashSet;

use mybudget_testsuite::*;

/// Every id in `value`: the strings under keys named `id` or ending in `_id`, other than
/// `ready_to_assign` (7.7).
fn ids_in(value: &Value, out: &mut HashSet<String>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if (k == "id" || k.ends_with("_id")) && v.is_string() {
                    let id = v.as_str().unwrap();
                    if id != "ready_to_assign" {
                        out.insert(id.to_owned());
                    }
                } else {
                    ids_in(v, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| ids_in(v, out)),
        _ => {}
    }
}

/// Every id a server serves.
fn all_ids(server: &Server, months: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    ids_in(&server.everything(months), &mut out);
    out
}

#[test]
fn spec_3_5_every_kind_of_id_is_a_lowercase_version_4_uuid() {
    let server = Server::start();
    build_rich_plan(&server, "Household");
    let ids = all_ids(&server, &rich_months());
    // Plans, accounts, transfer payees, payment categories, payees, groups (the internal one
    // too), categories and transactions (both halves of transfers).
    assert!(ids.len() >= 45, "only {} ids: {ids:?}", ids.len());
    let bad: Vec<&String> = ids.iter().filter(|id| !is_lowercase_v4_uuid(id)).collect();
    assert!(
        bad.is_empty(),
        "ids that aren't lowercase version 4 UUIDs: {bad:?}"
    );
}

#[test]
fn spec_3_5_example_ids_look_like_the_example() {
    let server = Server::start();
    let plan = server.create_plan(&json!({"name": "Household"}));
    let id = str_field(&plan, "id");
    assert!(
        is_lowercase_v4_uuid(&id),
        "plan id {id:?} isn't like 3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"
    );
    assert_eq!(id, id.to_lowercase());
    assert_status(
        &server.get(&format!("/plans/{id}")),
        200,
        "GET the plan by its id as given",
    );
}

#[test]
fn spec_3_5_ids_are_random() {
    // Random ids have no pattern: among a few hundred, no two share their first 8 or their
    // last 12 hex digits (the chance of that is about one in a hundred thousand).
    let server = Server::start();
    let mut ids = Vec::new();
    for i in 0..40 {
        ids.push(server.plan_id(&format!("Plan {i}")));
    }
    let plan = ids[0].clone();
    for i in 0..60 {
        ids.push(id_of(&server.create_payee(&plan, &format!("Payee {i}"))));
    }
    let b = Budget::new(&server);
    for i in 0..100 {
        ids.push(id_of(&server.create_transaction(&b.plan, &b.spend(-1 - i))));
    }
    for (what, part) in [("first 8", 0..8), ("last 12", 24..36)] {
        let mut seen = HashSet::new();
        for id in &ids {
            assert!(
                is_lowercase_v4_uuid(id),
                "{id:?} isn't a lowercase version 4 UUID"
            );
            assert!(
                seen.insert(&id[part.clone()]),
                "two ids share their {what} hex digits: {}",
                &id[part.clone()]
            );
        }
    }
}

#[test]
fn spec_3_5_servers_started_together_make_different_ids() {
    let servers: Vec<Server> = (0..4).map(|_| Server::start()).collect();
    let mut owner: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, server) in servers.iter().enumerate() {
        let b = CreditBudget::new(server);
        for n in 0..10 {
            b.txn(server, &b.checking, "2026-10-04", -1 - n, &b.groceries);
        }
        for id in all_ids(server, &months_between("2026-10", "2026-10")) {
            if let Some(j) = owner.insert(id.clone(), i) {
                panic!("servers {j} and {i} both made id {id}");
            }
        }
    }
    assert!(owner.len() >= 4 * 25, "only {} ids", owner.len());
}

#[test]
fn spec_3_5_ids_are_not_reused_across_restarts() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let mut seen = HashSet::new();
    let plan = server.plan_id("Household");
    seen.insert(plan.clone());
    let b_plan = Budget::new(&server);
    seen.extend(all_ids(&server, &[]));
    for round in 0..3 {
        // Make things and delete them, then restart.
        let gone = server.plan_id(&format!("Gone {round}"));
        let payee = id_of(&server.create_payee(&plan, &format!("Payee {round}")));
        let txn = server.create_transaction(&b_plan.plan, &b_plan.spend(-5));
        let card = server.add_account(&plan, &format!("Card {round}"), "creditCard", 0);
        for id in [
            gone.clone(),
            payee.clone(),
            id_of(&txn),
            id_of(&card),
            str_field(&card, "transfer_payee_id"),
            str_field(&card, "payment_category_id"),
        ] {
            assert!(seen.insert(id.clone()), "id {id} was used before");
        }
        assert_status(
            &server.delete(&format!("/plans/{gone}")),
            204,
            "DELETE a plan",
        );
        assert_status(
            &server.delete(&format!("/plans/{plan}/payees/{payee}")),
            204,
            "DELETE a payee",
        );
        assert_status(
            &server.delete_transaction(&b_plan.plan, &id_of(&txn)),
            204,
            "DELETE a transaction",
        );
        assert_status(
            &server.delete(&format!("/plans/{plan}/accounts/{}", id_of(&card))),
            204,
            "DELETE an account",
        );
        server.restart();
    }
    for i in 0..10 {
        let b = Budget::new(&server);
        let txn = server.create_transaction(&b.plan, &b.spend(-1 - i));
        let mut fresh = HashSet::new();
        ids_in(&server.plan_everything(&b.plan, &[]), &mut fresh);
        fresh.insert(id_of(&txn));
        fresh.insert(id_of(&server.create_payee(&plan, &format!("New {i}"))));
        for id in fresh {
            assert!(seen.insert(id.clone()), "id {id} was used before a restart");
        }
    }
}
