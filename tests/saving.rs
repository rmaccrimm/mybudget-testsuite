//! SPEC 15.10 (a change the server can't save) and the `500` it adds to 3.2 and 3.4.
//!
//! A change the server can't save is made by taking away write permission on the data
//! directory: no file can then be made, renamed or deleted in it. Changes inside an
//! existing plan file may or may not still be saved then, depending on how the server
//! writes, so those tests accept either outcome but check that it's all or nothing.

use std::fs;
use std::path::Path;

use mybudget_testsuite::*;

/// Takes away write permission on `dir`, checking that the test itself can then no longer
/// make files in it.
fn make_read_only(dir: &Path) {
    chmod(dir, 0o555);
    let probe = dir.join("probe");
    if fs::write(&probe, b"x").is_ok() {
        let _ = fs::remove_file(&probe);
        chmod(dir, 0o755);
        panic!(
            "test premise: files can still be made in a directory with mode 555 (running as root?)"
        );
    }
}

fn make_writable(dir: &Path) {
    chmod(dir, 0o755);
}

/// A plan id no server made.
const MISSING: &str = "/plans/00000000-0000-4000-8000-000000000000";

// ---- 3.2 ----

#[test]
fn spec_3_2_a_change_that_cannot_be_saved_gets_a_json_error() {
    let dir = DataDir::new();
    let server = dir.start();
    server.plan_id("Household");
    make_read_only(dir.path());
    let res = server.post("/plans", &json!({"name": "Garden"}));
    make_writable(dir.path());
    assert_error(&res, 500, "POST /plans that can't be saved");
    assert!(
        res.is_json_content_type(),
        "500's Content-Type is {:?}",
        res.content_type
    );
}

// ---- 3.4 ----

#[test]
fn spec_3_4_other_errors_come_before_a_failed_save() {
    let dir = DataDir::new();
    let server = dir.start();
    let b = Budget::new(&server);
    server.create_transaction(&b.plan, &b.spend(-1000));
    server.create_payee(&b.plan, "Shop");
    let plan = format!("/plans/{}", b.plan);
    let before = server.everything(&months_between("2026-09", "2026-11"));
    make_read_only(dir.path());
    let cases: Vec<(&str, String, Option<&str>, u16)> = vec![
        ("POST", "/plans".into(), Some(r#"{"name": ""}"#), 400),
        ("POST", "/plans".into(), Some("not json"), 400),
        (
            "POST",
            "/plans".into(),
            Some(r#"{"name": "Garden", "currency_code": "usd"}"#),
            400,
        ),
        ("PATCH", plan.clone(), Some(r#"{"name": 5}"#), 400),
        ("PATCH", MISSING.into(), Some(r#"{"name": "Garden"}"#), 404),
        ("DELETE", MISSING.into(), None, 404),
        ("PUT", plan.clone(), Some(r#"{"name": "Garden"}"#), 405),
        ("DELETE", "/plans".into(), None, 405),
        ("POST", b.path("/payees"), Some(r#"{"name": "Shop"}"#), 409),
        (
            "DELETE",
            b.path(&format!("/accounts/{}", b.checking.id)),
            None,
            409,
        ),
        (
            "PATCH",
            b.path(&format!("/accounts/{}", b.checking.id)),
            Some(r#"{"closed": true}"#),
            409,
        ),
        (
            "DELETE",
            b.path(&format!("/categories/{}", b.groceries)),
            None,
            409,
        ),
        (
            "DELETE",
            b.path(&format!("/category_groups/{}", b.group)),
            None,
            409,
        ),
        (
            "POST",
            b.path("/transactions"),
            Some(r#"{"account_id": "nope", "date": "2026-10-01", "amount": 1}"#),
            400,
        ),
    ];
    let mut got = Vec::new();
    for (method, path, body, _) in &cases {
        got.push(server.request_bytes(method, path, body.map(|b| b.as_bytes().to_vec())));
    }
    let valid = server.post("/plans", &json!({"name": "Garden"}));
    let after = server.everything(&months_between("2026-09", "2026-11"));
    make_writable(dir.path());
    for ((method, path, body, want), res) in cases.iter().zip(&got) {
        assert_error(
            res,
            *want,
            &format!("{method} {path} {body:?} with the data directory read-only"),
        );
    }
    assert_error(
        &valid,
        500,
        "a valid POST /plans with the data directory read-only",
    );
    assert_same_data(&after, &before, "after the refused requests");
}

// ---- 15.10 ----

#[test]
fn spec_15_10_a_plan_that_cannot_be_saved_is_not_made() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let household = server.plan_id("Household");
    make_read_only(dir.path());
    let res = server.post("/plans", &json!({"name": "Garden"}));
    let listed = ids_of(&server.list("/plans"));
    let files = dir.sqlite_names();
    make_writable(dir.path());
    assert_error(&res, 500, "POST /plans with the data directory read-only");
    assert_eq!(
        listed,
        vec![household.clone()],
        "plans after the failed POST"
    );
    assert_eq!(
        files,
        vec!["Household.sqlite"],
        "plan files after the failed POST"
    );
    // Once it can, it saves.
    let garden = server.plan_id("Garden");
    dir.assert_files(
        &["Garden.sqlite", "Household.sqlite"],
        "after POST /plans with the directory writable again",
    );
    server.restart();
    assert_eq!(
        ids_of(&server.list("/plans")),
        vec![household, garden],
        "plans after a restart"
    );
}

#[test]
fn spec_15_10_a_rename_that_cannot_be_saved_changes_nothing() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = build_rich_plan(&server, "Household");
    let before = server.everything(&rich_months());
    make_read_only(dir.path());
    let res = server.patch(
        &format!("/plans/{plan}"),
        &json!({"name": "Home", "currency_code": "GBP"}),
    );
    let after = server.everything(&rich_months());
    let files = dir.sqlite_names();
    make_writable(dir.path());
    assert_error(
        &res,
        500,
        "PATCH the plan's name with the data directory read-only",
    );
    assert_same_data(&after, &before, "after the failed rename");
    assert_eq!(
        files,
        vec!["Household.sqlite"],
        "plan files after the failed rename"
    );
    server.restart();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after the failed rename and a restart",
    );
    server.patch_ok(&format!("/plans/{plan}"), &json!({"name": "Home"}));
    dir.assert_files(
        &["Home.sqlite"],
        "after renaming with the directory writable again",
    );
}

#[test]
fn spec_15_10_a_deletion_that_cannot_be_saved_changes_nothing() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = build_rich_plan(&server, "Household");
    let before = server.everything(&rich_months());
    make_read_only(dir.path());
    let res = server.delete(&format!("/plans/{plan}"));
    let after = server.everything(&rich_months());
    let files = dir.sqlite_names();
    make_writable(dir.path());
    assert_error(
        &res,
        500,
        "DELETE the plan with the data directory read-only",
    );
    assert_same_data(&after, &before, "after the failed deletion");
    assert_eq!(
        files,
        vec!["Household.sqlite"],
        "plan files after the failed deletion"
    );
    server.restart();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after the failed deletion and a restart",
    );
    assert_status(
        &server.delete(&format!("/plans/{plan}")),
        204,
        "DELETE with the directory writable again",
    );
    dir.assert_files(&[], "after deleting the plan");
}

#[test]
fn spec_15_10_changes_inside_a_plan_are_saved_whole_or_not_at_all() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = CreditBudget::new(&server);
    let p = |rest: &str| format!("/plans/{}{rest}", b.plan);
    let spend = b.txn(&server, &b.checking, "2026-10-04", -1000, &b.groceries);
    let other = b.txn(&server, &b.visa, "2026-10-05", -2000, &b.groceries);
    let transfer = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-06", "amount": -500, "payee_id": b.savings.payee}),
    );
    let shop = id_of(&server.create_payee(&b.plan, "Shop"));
    let spare = id_of(&server.create_category(&b.plan, &b.group, "Spare"));
    server.assign(&b.plan, "2026-10", &spare, 700);
    let months = months_between("2026-09", "2026-12");
    let changes: Vec<(&str, String, Option<Value>)> = vec![
        (
            "POST",
            p("/transactions"),
            Some(
                json!({"account_id": b.checking.id, "date": "2026-10-07", "amount": -10, "category_id": b.household}),
            ),
        ),
        (
            "POST",
            p("/transactions"),
            Some(
                json!({"account_id": b.wallet.id, "date": "2026-10-08", "amount": -20, "payee_id": b.line.payee}),
            ),
        ),
        (
            "POST",
            p("/transactions"),
            Some(
                json!({"account_id": b.checking.id, "date": "2026-10-09", "amount": -30, "payee_name": "Brand New",
            "subtransactions": [{"amount": -10, "category_id": b.groceries}, {"amount": -20, "category_id": b.household}]}),
            ),
        ),
        (
            "PATCH",
            p(&format!("/transactions/{}", id_of(&spend))),
            Some(json!({"amount": -1500, "memo": "more", "flag_color": "red"})),
        ),
        (
            "PATCH",
            p(&format!("/transactions/{}", id_of(&transfer))),
            Some(json!({"date": "2026-11-01", "amount": -900})),
        ),
        (
            "DELETE",
            p(&format!("/transactions/{}", id_of(&other))),
            None,
        ),
        ("POST", p("/payees"), Some(json!({"name": "Fresh"}))),
        (
            "PATCH",
            p(&format!("/payees/{shop}")),
            Some(json!({"name": "Shop Ltd"})),
        ),
        (
            "POST",
            p("/accounts"),
            Some(
                json!({"name": "New Card", "type": "creditCard", "starting_balance": -100, "starting_date": "2026-10-02"}),
            ),
        ),
        (
            "PATCH",
            p(&format!("/accounts/{}", b.mortgage.id)),
            Some(json!({"note": "fixed rate", "name": "Home Loan"})),
        ),
        (
            "POST",
            p("/category_groups"),
            Some(json!({"name": "Later"})),
        ),
        (
            "PATCH",
            p(&format!("/category_groups/{}", b.group)),
            Some(json!({"hidden": true})),
        ),
        (
            "POST",
            p("/categories"),
            Some(json!({"group_id": b.group, "name": "Extra", "note": "n"})),
        ),
        (
            "PATCH",
            entry_path(&b.plan, "2026-10", &b.groceries),
            Some(json!({"assigned": 4000})),
        ),
        (
            "DELETE",
            format!(
                "{}?reassign_to={}",
                p(&format!("/categories/{spare}")),
                b.household
            ),
            None,
        ),
        (
            "PATCH",
            format!("/plans/{}", b.plan),
            Some(json!({"currency_code": "EUR"})),
        ),
    ];
    make_read_only(dir.path());
    let mut outcomes = Vec::new();
    for (method, path, body) in &changes {
        let what = format!("{method} {path} {body:?} with the data directory read-only");
        let before = server.everything(&months);
        let res = server.request_bytes(
            method,
            path,
            body.as_ref().map(|b| b.to_string().into_bytes()),
        );
        // (If this panics, dropping `dir` gives the permission back.)
        match res.status {
            500 => {
                assert_error(&res, 500, &what);
                assert_same_data(&server.everything(&months), &before, &what);
            }
            200 | 201 | 204 => {}
            other => panic!("{what}: status {other}: {}", res.text()),
        }
        outcomes.push(res.status);
    }
    let last = server.everything(&months);
    make_writable(dir.path());
    eprintln!("statuses with the data directory read-only: {outcomes:?}");
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &last,
        "after a restart: what was acknowledged, and nothing else",
    );
}

#[test]
fn spec_15_10_more_kinds_of_change_that_cannot_be_saved_change_nothing_and_can_be_made_later() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let b = CreditBudget::new(&server);
    let p = |rest: &str| format!("/plans/{}{rest}", b.plan);
    let spare_card = Card::from(&server.add_account(&b.plan, "Spare Card", "creditCard", 0));
    server.assign(&b.plan, "2026-10", &spare_card.payment, 500);
    let unused_payee = id_of(&server.create_payee(&b.plan, "Unused"));
    let empty_group = id_of(&server.create_group(&b.plan, "Empty"));
    let other_group = id_of(&server.create_group(&b.plan, "Other"));
    let unused_category = id_of(&server.create_category(&b.plan, &other_group, "Unused"));
    server.assign(&b.plan, "2026-11", &unused_category, 900);
    let plain = b.txn(&server, &b.checking, "2026-10-04", -1000, &b.groceries);
    let split = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-05", "amount": -300,
                "subtransactions": [{"amount": -100, "category_id": b.groceries}, {"amount": -200, "category_id": b.household}]}),
    );
    let to_transfer = b.txn(&server, &b.wallet, "2026-10-06", -400, &b.household);
    let transfer = b.transfer(&server, &b.checking, &b.savings, "2026-10-07", -500);
    let tracking = server.create_transaction(
        &b.plan,
        &json!({"account_id": b.checking.id, "date": "2026-10-08", "amount": -600, "payee_id": b.house.payee,
                "category_id": b.groceries}),
    );
    let payment = b.transfer(&server, &b.checking, &b.visa, "2026-10-09", -700);
    let txn = |t: &Value| p(&format!("/transactions/{}", id_of(t)));
    // Each is valid on the plan as it is now, and after all the ones before it.
    let changes: Vec<(&str, String, Option<Value>, u16)> = vec![
        (
            "DELETE",
            p(&format!("/accounts/{}", spare_card.id)),
            None,
            204,
        ),
        (
            "PATCH",
            p(&format!("/accounts/{}", b.mortgage.id)),
            Some(json!({"closed": true, "name": "Old Loan"})),
            200,
        ),
        (
            "POST",
            p("/accounts"),
            Some(
                json!({"name": "Brokerage", "type": "otherAsset", "starting_balance": 50000,
                                             "starting_date": "2026-10-03"}),
            ),
            201,
        ),
        (
            "POST",
            p("/accounts"),
            Some(
                json!({"name": "Store Card", "type": "creditCard", "starting_balance": -2500,
                                             "starting_date": "2026-10-03", "note": "store"}),
            ),
            201,
        ),
        (
            "PATCH",
            p(&format!("/accounts/{}", b.visa.id)),
            Some(json!({"name": "Visa Gold"})),
            200,
        ),
        ("DELETE", p(&format!("/payees/{unused_payee}")), None, 204),
        (
            "DELETE",
            p(&format!("/category_groups/{empty_group}")),
            None,
            204,
        ),
        (
            "PATCH",
            p(&format!("/category_groups/{other_group}")),
            Some(json!({"name": "Others", "hidden": true})),
            200,
        ),
        (
            "DELETE",
            p(&format!("/categories/{unused_category}")),
            None,
            204,
        ),
        (
            "PATCH",
            p(&format!("/categories/{}", b.household)),
            Some(json!({"group_id": other_group, "name": "Home", "hidden": true, "note": "moved"})),
            200,
        ),
        (
            "PATCH",
            p(&format!("/categories/{}", b.visa_payment)),
            Some(json!({"note": "pay in full", "hidden": true})),
            200,
        ),
        (
            "PATCH",
            txn(&plain),
            Some(json!({"category_id": null, "subtransactions": [
            {"amount": -400, "category_id": b.groceries, "memo": "food"}, {"amount": -600, "category_id": b.household}]})),
            200,
        ),
        (
            "PATCH",
            txn(&split),
            Some(json!({"subtransactions": [], "category_id": b.groceries})),
            200,
        ),
        (
            "PATCH",
            txn(&to_transfer),
            Some(json!({"payee_id": b.line.payee, "category_id": null})),
            200,
        ),
        (
            "PATCH",
            txn(&transfer),
            Some(json!({"payee_name": "Bank", "category_id": b.groceries})),
            200,
        ),
        (
            "PATCH",
            txn(&payment),
            Some(json!({"payee_id": b.line.payee})),
            200,
        ),
        (
            "DELETE",
            p(&format!(
                "/transactions/{}",
                str_field(&tracking, "transfer_transaction_id")
            )),
            None,
            204,
        ),
        (
            "PATCH",
            entry_path(&b.plan, "2026-11", &b.visa_payment),
            Some(json!({"assigned": 300})),
            200,
        ),
        (
            "POST",
            p("/transactions"),
            Some(json!({"account_id": b.house.id, "date": "2026-10-10", "amount": 100})),
            201,
        ),
        (
            "DELETE",
            format!(
                "{}?reassign_to={}",
                p(&format!("/categories/{}", b.groceries)),
                b.household
            ),
            None,
            204,
        ),
    ];
    let months = months_between("2026-09", "2026-12");
    let send = |server: &Server, (method, path, body, _): &(&str, String, Option<Value>, u16)| {
        server.request_bytes(
            method,
            path,
            body.as_ref().map(|b| b.to_string().into_bytes()),
        )
    };
    let describe = |(method, path, body, _): &(&str, String, Option<Value>, u16)| {
        format!("{method} {path} {body:?}")
    };

    make_read_only(dir.path());
    let mut all_refused = true;
    for change in &changes {
        let what = format!("{} with the data directory read-only", describe(change));
        let before = server.everything(&months);
        let res = send(&server, change);
        // (If this panics, dropping `dir` gives the permission back.)
        if res.status == 500 {
            assert_error(&res, 500, &what);
            assert_same_data(&server.everything(&months), &before, &what);
        } else {
            assert_status(&res, change.3, &what);
            all_refused = false;
        }
    }
    let last = server.everything(&months);
    make_writable(dir.path());
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &last,
        "after a restart: what was acknowledged, and nothing else",
    );

    // Now they can be saved, the same changes are made.
    if !all_refused {
        eprintln!(
            "some changes were saved with the data directory read-only, so they aren't made again"
        );
        return;
    }
    for change in &changes {
        assert_status(
            &send(&server, change),
            change.3,
            &format!(
                "{} with the data directory writable again",
                describe(change)
            ),
        );
    }
    let made = server.everything(&months);
    server.restart();
    assert_same_data(
        &server.everything(&months),
        &made,
        "after making the changes and a restart",
    );
}
