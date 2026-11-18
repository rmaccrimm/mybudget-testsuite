//! SPEC 15.2 to 15.4: one SQLite file per plan, how it's named, and how renaming and
//! deleting a plan change it.

use std::fs;

use mybudget_testsuite::*;

fn rename(server: &Server, plan: &str, name: &str) {
    server.patch_ok(&format!("/plans/{plan}"), &json!({ "name": name }));
}

/// Creates plans named `names` on a server on a fresh directory, and asserts that the
/// directory then holds exactly `expected` (in any order).
fn assert_names_give(cases: &[(&str, &str)], what: &str) {
    let dir = DataDir::new();
    let server = dir.start();
    for (name, _) in cases {
        server.plan_id(name);
    }
    let expected: Vec<&str> = cases.iter().map(|(_, file)| *file).collect();
    dir.assert_files(&expected, &format!("{what}: plans named {:?}", cases.iter().map(|(n, _)| n).collect::<Vec<_>>()));
}

// ---- 15.2 ----

#[test]
fn spec_15_2_each_plan_has_a_file_named_after_it() {
    let dir = DataDir::new();
    let server = dir.start();
    server.plan_id("Household");
    dir.assert_files(&["Household.sqlite"], "one plan");
    server.plan_id("Garden");
    dir.assert_files(&["Garden.sqlite", "Household.sqlite"], "two plans");
    for name in ["Garden.sqlite", "Household.sqlite"] {
        assert!(integrity_ok(dir.file(name)), "{name} isn't a sound SQLite database");
    }
}

#[test]
fn spec_15_2_a_plans_file_holds_everything_in_the_plan() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    let garden = build_rich_plan(&server, "Garden");
    let before = server.plan_everything(&garden, &rich_months());
    server.kill();
    // Garden's file alone, in a directory of its own.
    let alone = DataDir::new();
    copy_file(dir.file("Garden.sqlite"), alone.file("Garden.sqlite"));
    let other = alone.start();
    assert_eq!(ids_of(&other.list("/plans")), vec![garden.clone()], "plans served from Garden.sqlite alone");
    assert_same_data(&other.plan_everything(&garden, &rich_months()), &before, "Garden.sqlite on its own");
}

#[test]
fn spec_15_2_clashing_names_add_the_first_8_characters_of_the_id() {
    let dir = DataDir::new();
    let server = dir.start();
    server.plan_id("Household");
    let second = server.plan_id("Household");
    let third = server.plan_id("Household");
    server.plan_id("Bills/Rent");
    let colon = server.plan_id("Bills:Rent");
    dir.assert_files(
        &[
            "Household.sqlite",
            &suffixed("Household", &second),
            &suffixed("Household", &third),
            "Bills_Rent.sqlite",
            &suffixed("Bills_Rent", &colon),
        ],
        "after three plans named Household and two whose safe name is Bills_Rent",
    );
}

#[test]
fn spec_15_2_names_the_file_system_treats_as_one_clash() {
    for (first, second) in [
        ("Household", "household"),
        ("HOUSEHOLD", "Household"),
        ("Café", "Cafe\u{301}"),
        ("Ärger", "ärger"),
        ("Plan A", "Plan a"),
    ] {
        let dir = DataDir::new();
        let server = dir.start();
        server.plan_id(first);
        let id = server.plan_id(second);
        let first_file = format!("{first}.sqlite");
        let second_file = format!("{second}.sqlite");
        let expected = if same_file_name(&first_file, &second_file) { suffixed(second, &id) } else { second_file };
        dir.assert_files(&[&first_file, &expected], &format!("plans named {first:?} then {second:?}"));
    }
}

#[test]
fn spec_15_2_never_overwrites_a_file_it_did_not_make_for_the_plan() {
    let dir = DataDir::new();
    fs::write(dir.file("Household.sqlite"), b"not a database, but somebody's file").unwrap();
    fs::write(dir.file("Garden.sqlite"), b"").unwrap();
    plant_sqlite(dir.file("Bills.sqlite"), "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('keep me');");
    let planted = ["Household.sqlite", "Garden.sqlite", "Bills.sqlite"];
    let bytes: Vec<Vec<u8>> = planted.iter().map(|n| read_bytes(dir.file(n))).collect();
    let server = dir.start();
    let household = server.plan_id("Household");
    let garden = server.plan_id("Garden");
    let bills = server.plan_id("Bills");
    let other = server.plan_id("Other");
    rename(&server, &other, "Bills");
    dir.assert_files(
        &[
            "Household.sqlite",
            "Garden.sqlite",
            "Bills.sqlite",
            &suffixed("Household", &household),
            &suffixed("Garden", &garden),
            &suffixed("Bills", &bills),
            &suffixed("Bills", &other),
        ],
        "plans named like files already there",
    );
    for (name, was) in planted.iter().zip(&bytes) {
        assert_eq!(&read_bytes(dir.file(name)), was, "{name} was changed");
    }
}

#[test]
fn spec_15_2_plans_named_alike_at_the_same_time_get_their_own_files() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let others: Vec<String> = (0..8).map(|i| server.plan_id(&format!("Other {i}"))).collect();
    let remote = server.remote();
    let made = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for other in &others {
            let (remote, made) = (&remote, &made);
            scope.spawn(move || {
                let res = remote.try_request("POST", "/plans", Some(&json!({"name": "Same"}))).expect("POST /plans");
                assert_eq!(res.status, 201, "POST /plans: {}", res.text());
                made.lock().unwrap().push(id_of(&res.json()));
                let res = remote.try_request("PATCH", &format!("/plans/{other}"), Some(&json!({"name": "Same"}))).expect("PATCH");
                assert_eq!(res.status, 200, "PATCH the plan's name: {}", res.text());
            });
        }
    });
    let mut same = made.into_inner().unwrap();
    same.extend(others);
    let files = dir.sqlite_names();
    assert_eq!(files.len(), 16, "16 plans named Same, in files {files:?}");
    assert!(files.contains(&"Same.sqlite".to_owned()), "no Same.sqlite in {files:?}");
    let unsuffixed: Vec<&String> = same.iter().filter(|id| !files.contains(&suffixed("Same", id))).collect();
    assert_eq!(unsuffixed.len(), 1, "every plan but the one in Same.sqlite has a suffixed file: {files:?}");
    server.restart();
    let plans = server.list("/plans");
    assert_eq!(plans.len(), 16, "plans after a restart");
    assert!(plans.iter().all(|p| p["name"] == "Same"), "plans after a restart: {plans:?}");
}

#[test]
fn spec_15_2_a_name_like_another_plans_suffixed_file_clashes_with_it() {
    let dir = DataDir::new();
    let mut server = dir.start();
    server.plan_id("Household");
    let second = server.plan_id("Household");
    let second_file = suffixed("Household", &second);
    let stem = second_file.strip_suffix(".sqlite").unwrap().to_owned();
    let third = server.plan_id(&stem);
    let fourth = server.plan_id("Garden");
    server.patch_ok(&format!("/plans/{fourth}"), &json!({ "name": stem }));
    dir.assert_files(
        &["Household.sqlite", &second_file, &suffixed(&stem, &third), &suffixed(&stem, &fourth)],
        &format!("after making and renaming plans named {stem:?}"),
    );
    server.restart();
    assert_eq!(server.get_json(&format!("/plans/{second}"))["name"], "Household", "the second plan after a restart");
    assert_eq!(server.list("/plans").len(), 4, "plans after a restart");
}

#[test]
fn spec_15_2_a_directory_with_the_files_name_counts_as_taken() {
    let dir = DataDir::new();
    fs::create_dir(dir.file("Household.sqlite")).unwrap();
    let server = dir.start();
    let id = server.plan_id("Household");
    assert!(dir.file(&suffixed("Household", &id)).is_file(), "the data directory holds {:?}", dir.names());
    assert!(dir.file("Household.sqlite").is_dir(), "the directory Household.sqlite is gone");
}

#[test]
fn spec_15_2_a_deleted_plans_file_name_is_free_again() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let first = server.plan_id("Household");
    let second = server.plan_id("Household");
    assert_status(&server.delete(&format!("/plans/{first}")), 204, "DELETE the first Household");
    let third = server.plan_id("Household");
    dir.assert_files(&["Household.sqlite", &suffixed("Household", &second)], "after deleting the first Household and making another");
    server.restart();
    assert_eq!(ids_of(&server.list("/plans")), vec![second, third.clone()], "plans after a restart");
    rename(&server, &third, "Home");
    assert_eq!(server.get_json(&format!("/plans/{third}"))["name"], "Home");
}

// ---- 15.3 ----

#[test]
fn spec_15_3_examples() {
    assert_names_give(
        &[
            ("Household", "Household.sqlite"),
            ("Bills/Rent: 2027", "Bills_Rent_ 2027.sqlite"),
            (" .hidden. ", "hidden.sqlite"),
            ("...", "Plan.sqlite"),
        ],
        "15.3's examples",
    );
}

#[test]
fn spec_15_3_control_characters_and_reserved_punctuation_become_underscores() {
    assert_names_give(
        &[
            ("a/b\\c:d*e?f\"g<h>i|j", "a_b_c_d_e_f_g_h_i_j.sqlite"),
            ("nul\u{0}here", "nul_here.sqlite"),
            ("\u{1}low\u{1f}", "_low_.sqlite"),
            ("del\u{7f}", "del_.sqlite"),
            ("line\nbreak\rhere", "line_break_here.sqlite"),
            ("//", "__.sqlite"),
            // U+0080 isn't in the list, so it stays.
            ("c1\u{80}kept", "c1\u{80}kept.sqlite"),
            ("keep #%&'()+,;=@[]^`{}~!$ these", "keep #%&'()+,;=@[]^`{}~!$ these.sqlite"),
        ],
        "replaced characters",
    );
}

#[test]
fn spec_15_3_characters_are_replaced_before_white_space_is_trimmed() {
    // Tab, newline and the other control characters that are white space become `_`
    // first, so they are never trimmed.
    assert_names_give(
        &[
            ("\tTabbed\n", "_Tabbed_.sqlite"),
            (" \u{1} ", "_.sqlite"),
            ("\u{b}. Vertical .\u{c}", "_. Vertical ._.sqlite"),
            (". :x.", "_x.sqlite"),
        ],
        "replacing before trimming",
    );
}

#[test]
fn spec_15_3_unicode_white_space_and_dots_are_trimmed_from_both_ends() {
    assert_names_give(
        &[
            ("\u{3000}. Ideographic .\u{a0}", "Ideographic.sqlite"),
            ("\u{85}Next line\u{2029}", "Next line.sqlite"),
            ("\u{1680}\u{2007}Ogham.\u{205f}", "Ogham.sqlite"),
            ("..a . b..", "a . b.sqlite"),
            ("My . Budget", "My . Budget.sqlite"),
            // Not white space, so kept.
            ("\u{200b}Zero width", "\u{200b}Zero width.sqlite"),
            ("Budget.sqlite", "Budget.sqlite.sqlite"),
            (" .sqlite", "sqlite.sqlite"),
        ],
        "trimming",
    );
}

#[test]
fn spec_15_3_long_names_are_cut_to_200_bytes_of_whole_characters() {
    let euro = |n: usize| "€".repeat(n);
    let smile = |n: usize| "😀".repeat(n);
    let cases = [
        // 201 bytes: cut to 66 three-byte characters (198 bytes).
        (euro(67), euro(66)),
        // 201 bytes: cut after 49 four-byte characters (197 bytes), not inside the 50th.
        (format!("a{}", smile(50)), format!("a{}", smile(49))),
        // Exactly 200 bytes: kept.
        ("é".repeat(100), "é".repeat(100)),
        // Cut to "x", 66 euros and ".", then trimmed.
        (format!("x{}. €", euro(66)), format!("x{}", euro(66))),
        // The `/` becomes `_` before the cut.
        (format!("{}/😀z", smile(49)), format!("{}_", smile(49))),
    ];
    for (name, _) in &cases {
        assert!(name.len() > 200 || name.len() == 200, "test premise: {} bytes", name.len());
        assert!(name.chars().count() <= 100, "test premise: {} characters", name.chars().count());
    }
    let expected: Vec<(String, String)> = cases.iter().map(|(n, safe)| (n.clone(), format!("{safe}.sqlite"))).collect();
    let pairs: Vec<(&str, &str)> = expected.iter().map(|(n, f)| (n.as_str(), f.as_str())).collect();
    assert_names_give(&pairs, "long names");
}

#[test]
fn spec_15_3_a_name_with_nothing_left_is_plan() {
    let dir = DataDir::new();
    let server = dir.start();
    server.plan_id("...");
    let second = server.plan_id(" . ");
    let third = server.plan_id(".\u{3000}.\u{a0}");
    let named_plan = server.plan_id("Plan");
    dir.assert_files(
        &["Plan.sqlite", &suffixed("Plan", &second), &suffixed("Plan", &third), &suffixed("Plan", &named_plan)],
        "plans whose safe names are all Plan",
    );
}

// ---- 15.4 ----

#[test]
fn spec_15_4_renaming_a_plan_renames_its_file() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = build_rich_plan(&server, "Household");
    rename(&server, &plan, "Home");
    dir.assert_files(&["Home.sqlite"], "after renaming Household to Home");
    let before = server.everything(&rich_months());
    server.restart();
    assert_same_data(&server.everything(&rich_months()), &before, "after the rename and a restart");
    rename(&server, &plan, "Bills/Rent: 2027");
    dir.assert_files(&["Bills_Rent_ 2027.sqlite"], "after renaming to Bills/Rent: 2027");
}

#[test]
fn spec_15_4_a_plans_own_file_never_clashes() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = server.plan_id("Household");
    rename(&server, &plan, "household");
    dir.assert_files(&["household.sqlite"], "after renaming Household to household");
    rename(&server, &plan, "HOUSEHOLD");
    dir.assert_files(&["HOUSEHOLD.sqlite"], "after renaming to HOUSEHOLD");
    rename(&server, &plan, "Cafe\u{301}");
    rename(&server, &plan, "Café");
    dir.assert_files(&["Café.sqlite"], "after renaming from a decomposed é to a composed one");
    server.restart();
    assert_eq!(server.get_json(&format!("/plans/{plan}"))["name"], "Café");

    // A plan whose file has a suffix, renamed to exactly that file's stem.
    let other = server.plan_id("Café");
    let other_file = suffixed("Café", &other);
    dir.assert_files(&["Café.sqlite", &other_file], "two plans named Café");
    let stem = other_file.strip_suffix(".sqlite").unwrap().to_owned();
    rename(&server, &other, &stem);
    dir.assert_files(&["Café.sqlite", &other_file], &format!("after renaming the second Café to {stem:?}"));
}

#[test]
fn spec_15_4_the_same_safe_name_keeps_the_file_name_and_suffix() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let first = server.plan_id("Household");
    let second = server.plan_id("Household");
    let second_file = suffixed("Household", &second);
    rename(&server, &second, "Household.");
    dir.assert_files(&["Household.sqlite", &second_file], "after renaming the second Household to Household.");
    // Its suffix stays even once the name it clashed with is free.
    assert_status(&server.delete(&format!("/plans/{first}")), 204, "DELETE the first Household");
    for name in [" Household ", "Household", "..Household"] {
        rename(&server, &second, name);
        dir.assert_files(&[&second_file], &format!("after renaming it to {name:?}"));
    }
    server.patch_ok(&format!("/plans/{second}"), &json!({"currency_code": "EUR"}));
    dir.assert_files(&[&second_file], "after changing its currency");
    server.restart();
    dir.assert_files(&[&second_file], "after a restart");
    // A new safe name drops the suffix when nothing clashes.
    rename(&server, &second, "Home");
    dir.assert_files(&["Home.sqlite"], "after renaming it to Home");
    rename(&server, &second, "Household");
    dir.assert_files(&["Household.sqlite"], "after renaming it back to Household");

    let slash = server.plan_id("Bills/Rent");
    rename(&server, &slash, "Bills:Rent");
    rename(&server, &slash, "Bills|Rent");
    dir.assert_files(&["Household.sqlite", "Bills_Rent.sqlite"], "after renames that keep the safe name Bills_Rent");
}

#[test]
fn spec_15_4_renaming_onto_a_taken_name_adds_the_suffix() {
    let dir = DataDir::new();
    let server = dir.start();
    server.plan_id("Household");
    let garden = server.plan_id("Garden");
    rename(&server, &garden, "Household");
    dir.assert_files(&["Household.sqlite", &suffixed("Household", &garden)], "after renaming Garden to Household");
    // Its own file never counts, but the other plan's may (15.2).
    rename(&server, &garden, "household");
    let expected = if same_file_name("Household.sqlite", "household.sqlite") {
        suffixed("household", &garden)
    } else {
        "household.sqlite".to_owned()
    };
    dir.assert_files(&["Household.sqlite", &expected], "after renaming the second plan to household");
}

#[test]
fn spec_15_4_renaming_a_plan_whose_file_was_renamed_by_hand() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let plan = server.plan_id("Household");
    server.kill();
    fs::rename(dir.file("Household.sqlite"), dir.file("Whatever.sqlite")).unwrap();
    server.restart();
    // The old safe name is Household, so a new safe name renames the file.
    rename(&server, &plan, "Home");
    dir.assert_files(&["Home.sqlite"], "after renaming the plan to Home");
    assert_status(&server.delete(&format!("/plans/{plan}")), 204, "DELETE the plan");
    dir.assert_files(&[], "after deleting the plan");
}

#[test]
fn spec_15_4_deleting_a_plan_deletes_its_file() {
    let dir = DataDir::new();
    let mut server = dir.start();
    let first = build_rich_plan(&server, "Household");
    let second = server.plan_id("Household");
    let garden = server.plan_id("Garden");
    // After a restart, the server still knows which file is whose.
    server.restart();
    assert_status(&server.delete(&format!("/plans/{second}")), 204, "DELETE the second Household");
    dir.assert_files(&["Household.sqlite", "Garden.sqlite"], "after deleting the second Household");
    assert_status(&server.delete(&format!("/plans/{first}")), 204, "DELETE the first Household");
    dir.assert_files(&["Garden.sqlite"], "after deleting the first Household");
    server.restart();
    assert_eq!(ids_of(&server.list("/plans")), vec![garden], "plans after a restart");
    assert_error(&server.get(&format!("/plans/{first}")), 404, "GET a deleted plan after a restart");
}
