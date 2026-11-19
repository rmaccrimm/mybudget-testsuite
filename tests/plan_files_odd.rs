//! SPEC 15.2, 15.7 and 3.10 with unusual things in the data directory: links to a plan's
//! own file, files the server can't read, names with line breaks, named pipes, and a
//! directory nothing can be saved in.

use std::fs;
use std::os::unix::fs::{FileTypeExt, symlink};
use std::path::Path;
use std::time::Duration;

use mybudget_testsuite::*;

fn rename(server: &Server, plan: &str, name: &str) {
    server.patch_ok(&format!("/plans/{plan}"), &json!({ "name": name }));
}

/// Waits for a line on stderr that holds every one of `parts` and, besides them, at least
/// three letters (a reason); panics if none comes.
fn assert_one_line_names(server: &Server, parts: &[&str], what: &str) {
    let found = server
        .process
        .wait_for_stderr(Duration::from_secs(5), |line| {
            if !parts.iter().all(|p| line.contains(p)) {
                return false;
            }
            let mut rest = line.to_owned();
            for p in parts {
                rest = rest.replace(p, " ");
            }
            rest.chars().filter(|c| c.is_alphabetic()).count() >= 3
        });
    assert!(
        found,
        "{what}: no one line on stderr holds {parts:?} and a reason; stderr: {:?}",
        server.process.stderr_lines()
    );
}

/// Asserts that `path` is still a symbolic link to `target`.
fn assert_link(path: &Path, target: &Path, what: &str) {
    let meta = fs::symlink_metadata(path)
        .unwrap_or_else(|e| panic!("{what}: the link {} is gone: {e}", path.display()));
    assert!(
        meta.file_type().is_symlink(),
        "{what}: {} is no longer a symbolic link: {meta:?}",
        path.display()
    );
    assert_eq!(
        fs::read_link(path).unwrap(),
        target,
        "{what}: the link {} was changed",
        path.display()
    );
}

// ---- 15.2 ----

#[test]
fn spec_15_2_renaming_never_overwrites_a_link_to_the_plans_own_file() {
    // A link is something in the directory that has a name (15.2), and the server didn't
    // make it, even when it leads to the plan's own file. The links' names end in .SQLITE,
    // so the server doesn't read them as plan files (15.5), but they can still clash.
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = s.plan_id("Household");
    let garden = s.plan_id("Garden");
    let home = s.plan_id("Home");
    let before = s.everything(&[]);
    s.kill();
    // Household's link has the name Household's file gets as Bills; Garden's has the name
    // with 8 characters of Garden's id that its file gets as Home, once Home.sqlite is taken.
    let bills_link = dir.file("Bills.SQLITE");
    let bills_target = Path::new("Household.sqlite");
    symlink(bills_target, &bills_link).unwrap();
    let home_link = dir.file(&format!(
        "{}.SQLITE",
        suffixed("Home", &garden).strip_suffix(".sqlite").unwrap()
    ));
    let home_target = dir.file("Garden.sqlite");
    symlink(&home_target, &home_link).unwrap();
    s.restart();
    assert_same_data(
        &s.everything(&[]),
        &before,
        "with the links beside the plans",
    );

    rename(&s, &household, "Bills");
    assert_link(
        &bills_link,
        bills_target,
        "after renaming Household to Bills",
    );
    rename(&s, &garden, "Home");
    assert_link(&home_link, &home_target, "after renaming Garden to Home");
    let ignores_case = same_file_name("Bills.sqlite", "Bills.SQLITE");
    let (bills_file, home_file) = if ignores_case {
        (
            suffixed("Bills", &household),
            fully_suffixed("Home", &garden),
        )
    } else {
        ("Bills.sqlite".to_owned(), suffixed("Home", &garden))
    };
    dir.assert_files(
        &[&bills_file, &home_file, "Home.sqlite"],
        "after renaming Household to Bills and Garden to Home",
    );

    s.restart();
    let names: Vec<String> = s
        .list("/plans")
        .iter()
        .map(|p| str_field(p, "name"))
        .collect();
    assert_eq!(names, ["Bills", "Home", "Home"], "plans after a restart");
    assert_eq!(
        ids_of(&s.list("/plans")),
        [household, garden, home],
        "plan ids after a restart"
    );
}

// ---- 15.7 ----

#[test]
fn spec_15_7_a_skipped_file_with_a_line_break_in_its_name_is_named_on_one_line() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    let name = "First half\nsecond half.sqlite";
    fs::write(dir.file(name), b"not a plan file, and oddly named").unwrap();
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "beside a skipped file with a line break in its name",
    );
    assert_one_line_names(
        &s,
        &["First half", "second half.sqlite"],
        "the skipped file First half\\nsecond half.sqlite",
    );
    assert_eq!(
        read_bytes(dir.file(name)),
        b"not a plan file, and oddly named",
        "the skipped file was changed"
    );
    assert_eq!(ids_of(&s.list("/plans")), [household], "plans served");
}

#[test]
fn spec_15_7_a_skip_report_stays_on_one_line_when_the_directory_has_a_line_break() {
    // The report names the file; if it names it with the directory's path, that path's
    // line break mustn't split the report either.
    let scratch = Scratch::new();
    let data = scratch.join("before-break\nafter-break");
    let mut s = Launch::new().data(&data).start();
    let household = build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    let junk = data.join("Junk.sqlite");
    fs::write(&junk, b"not a plan file").unwrap();
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "in a directory with a line break in its name, beside a skipped file",
    );
    assert_one_line_names(&s, &["Junk.sqlite"], "the skipped file Junk.sqlite");
    let lines = s.process.stderr_lines();
    assert!(
        lines
            .iter()
            .all(|line| !line.contains("after-break") || line.contains("before-break")),
        "a line on stderr holds only part of the directory's name, so a report was split: \
         {lines:?}"
    );
    assert_eq!(
        read_bytes(&junk),
        b"not a plan file",
        "Junk.sqlite was changed"
    );
    assert_eq!(ids_of(&s.list("/plans")), [household], "plans served");
}

#[test]
fn spec_15_7_a_plan_file_the_server_cannot_read_is_skipped_and_left_alone() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    s.add_account(&garden, "Checking", "checking", 1000);
    let household_before = s.plan_everything(&household, &rich_months());
    let garden_before = s.plan_everything(&garden, &rich_months());
    s.kill();
    let file = dir.file("Garden.sqlite");
    let bytes = read_bytes(&file);
    chmod(&file, 0o000);
    assert!(
        fs::read(&file).is_err(),
        "test premise: Garden.sqlite can still be read with mode 000 (running as root?)"
    );
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household.clone()],
        "plans served while Garden.sqlite can't be read"
    );
    assert_same_data(
        &s.plan_everything(&household, &rich_months()),
        &household_before,
        "the plan served beside it",
    );
    assert_one_line_names(&s, &["Garden.sqlite"], "the file that can't be read");
    // Its name still counts as taken.
    let again = s.plan_id("Garden");
    dir.assert_files(
        &[
            "Household.sqlite",
            "Garden.sqlite",
            &suffixed("Garden", &again),
        ],
        "after making another plan named Garden",
    );
    s.kill();
    chmod(&file, 0o644);
    assert!(read_bytes(&file) == bytes, "Garden.sqlite was changed");
    // Readable again, it's served as it was.
    s.restart();
    assert_eq!(
        ids_of(&s.list("/plans")),
        vec![household, garden.clone(), again],
        "plans once Garden.sqlite can be read again"
    );
    assert_same_data(
        &s.plan_everything(&garden, &rich_months()),
        &garden_before,
        "Garden once its file can be read again",
    );
}

#[test]
fn spec_15_7_a_named_pipe_ending_in_sqlite_is_skipped_and_the_server_starts() {
    let dir = DataDir::new();
    let mut s = dir.start();
    let household = build_rich_plan(&s, "Household");
    let before = s.everything(&rich_months());
    s.kill();
    let pipe = dir.file("Pipe.sqlite");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .expect("running mkfifo");
    assert!(made.success(), "test premise: mkfifo failed");
    // Nothing ever writes to the pipe, so reading it waits for ever.
    s.restart();
    assert_same_data(
        &s.everything(&rich_months()),
        &before,
        "beside a named pipe called Pipe.sqlite",
    );
    assert_eq!(ids_of(&s.list("/plans")), [household], "plans served");
    assert!(
        fs::symlink_metadata(&pipe).unwrap().file_type().is_fifo(),
        "Pipe.sqlite is no longer a named pipe"
    );
    let id = s.plan_id("Pipe");
    dir.assert_files(
        &["Household.sqlite", "Pipe.sqlite", &suffixed("Pipe", &id)],
        "after making a plan named Pipe",
    );
}

// ---- 15.10 ----

#[test]
fn spec_15_10_changes_to_a_plan_whose_file_is_read_only_are_saved_whole_or_not_at_all() {
    // The file is a plan file the server can read, so it's served (15.7); the directory can
    // still be written in, so a server may or may not find a way to save changes to it.
    // Either way, each change is made in full and kept, or refused with 500 and not made.
    let dir = DataDir::new();
    let mut s = dir.start();
    let plan = build_rich_plan(&s, "Household");
    let garden = s.plan_id("Garden");
    let months = rich_months();
    let before = s.everything(&months);
    s.kill();
    let file = dir.file("Household.sqlite");
    chmod(&file, 0o444);
    if fs::OpenOptions::new().write(true).open(&file).is_ok() {
        panic!("test premise: a file with mode 444 can still be written (running as root?)");
    }
    s.restart();
    assert_same_data(
        &s.everything(&months),
        &before,
        "with Household.sqlite read-only",
    );
    let checking = id_of(&s.accounts(&plan)[0]);
    let p = |rest: &str| format!("/plans/{plan}{rest}");
    let changes: Vec<(&str, String, Option<Value>)> = vec![
        (
            "PATCH",
            p(""),
            Some(json!({"name": "Home", "currency_code": "GBP"})),
        ),
        (
            "POST",
            p("/transactions"),
            Some(
                json!({"account_id": checking, "date": "2026-10-28", "amount": -700, "payee_name": "Late Shop",
                       "category_id": "ready_to_assign"}),
            ),
        ),
        ("PATCH", p(""), Some(json!({"name": "Household."}))),
        (
            "POST",
            p("/category_groups"),
            Some(json!({"name": "Later"})),
        ),
        ("PATCH", p(""), Some(json!({"name": "Garden"}))),
    ];
    for (method, path, body) in &changes {
        let what = format!("{method} {path} {body:?} with Household.sqlite read-only");
        let data = s.everything(&months);
        let names = dir.names();
        let res = s.request_bytes(
            method,
            path,
            body.as_ref().map(|b| b.to_string().into_bytes()),
        );
        match res.status {
            500 => {
                assert_error(&res, 500, &what);
                assert_same_data(&s.everything(&months), &data, &what);
                assert_eq!(dir.names(), names, "{what}: the data directory changed");
            }
            200 | 201 => {}
            other => panic!("{what}: status {other}: {}", res.text()),
        }
    }
    let last = s.everything(&months);
    s.restart();
    assert_same_data(
        &s.everything(&months),
        &last,
        "after a restart: what was acknowledged, and nothing else",
    );
    assert_eq!(
        ids_of(&s.list("/plans")),
        [plan, garden],
        "plans after a restart"
    );
}

// ---- 3.10 ----

#[test]
fn spec_3_10_a_patch_with_nothing_to_change_returns_200_when_nothing_can_be_saved() {
    // Such a PATCH changes nothing, so there's nothing to save.
    let dir = DataDir::new();
    let s = dir.start();
    let b = CreditBudget::new(&s);
    let txn = b.txn(&s, &b.checking, "2026-10-04", -1000, &b.groceries);
    let transfer = b.transfer(&s, &b.checking, &b.visa, "2026-10-05", -500);
    let payee = s.create_payee(&b.plan, "Shop");
    let p = |rest: String| format!("/plans/{}{rest}", b.plan);
    let paths = [
        p(String::new()),
        p(format!("/accounts/{}", b.checking.id)),
        p(format!("/accounts/{}", b.visa.id)),
        p(format!("/payees/{}", id_of(&payee))),
        p(format!("/payees/{}", b.checking.payee)),
        p(format!("/category_groups/{}", b.group)),
        p(format!("/categories/{}", b.groceries)),
        p(format!("/categories/{}", b.visa_payment)),
        p(format!("/transactions/{}", id_of(&txn))),
        p(format!("/transactions/{}", id_of(&transfer))),
        p(format!(
            "/transactions/{}",
            str_field(&transfer, "transfer_transaction_id")
        )),
        entry_path(&b.plan, "2026-10", &b.groceries),
        entry_path(&b.plan, "2026-11", &b.visa_payment),
    ];
    let months = months_between("2026-09", "2026-12");
    let before = s.everything(&months);
    let names = dir.names();
    chmod(dir.path(), 0o555);
    if fs::write(dir.file("probe"), b"x").is_ok() {
        panic!("test premise: files can still be made in a directory with mode 555");
    }
    let mut got = Vec::new();
    for path in &paths {
        for body in [json!({}), json!({"no_such_field": 1})] {
            got.push((path, body.clone(), s.patch(path, &body), s.get(path)));
        }
    }
    let after = s.everything(&months);
    chmod(dir.path(), 0o755);
    for (path, body, res, get) in &got {
        let what = format!("PATCH {path} {body} with the data directory read-only");
        assert_status(res, 200, &what);
        assert_eq!(
            known_fields(&res.json()),
            known_fields(&get.json()),
            "{what}: the response isn't what GET returns"
        );
    }
    assert_same_data(&after, &before, "after the PATCHes");
    assert_eq!(dir.names(), names, "the data directory changed");
}
