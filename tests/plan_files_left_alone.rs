//! SPEC 15.5 and 15.9: what a server, or `migrate`, does to the things beside a plan file.
//! A server ignores everything in its data directory whose name doesn't end in `.sqlite`,
//! folders and links included, whatever their names; and migrating a file to its own
//! version changes nothing, so it needs nothing but the file.

use std::fs;
use std::path::Path;

use mybudget_testsuite::*;

/// What a folder holds: each entry's name, and for a file its bytes (folders hold `None`).
fn folder_contents(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    list_names(dir)
        .into_iter()
        .map(|name| {
            let path = dir.join(&name);
            let bytes = path.is_file().then(|| read_bytes(&path));
            (name, bytes)
        })
        .collect()
}

// ---- 3.10 ----

#[test]
fn spec_3_10_a_patch_with_no_fields_it_recognises_returns_200_while_nothing_can_be_saved() {
    let dir = DataDir::new();
    let server = dir.start();
    let plan = build_rich_plan(&server, "Household");
    let p = |rest: &str| format!("/plans/{plan}{rest}");
    let account = id_of(&server.list(&p("/accounts"))[0]);
    let payee = server
        .list(&p("/payees"))
        .iter()
        .find(|payee| payee["transfer_account_id"].is_null())
        .map(id_of)
        .expect("the rich plan has a payee that isn't a transfer payee");
    let groups = server.list(&p("/categories"));
    let group = &groups[1];
    let category = id_of(&group["categories"][0]);
    let transaction = id_of(&server.list(&p("/transactions"))[0]);
    let paths = [
        p(""),
        p(&format!("/accounts/{account}")),
        p(&format!("/payees/{payee}")),
        p(&format!("/category_groups/{}", id_of(group))),
        p(&format!("/categories/{category}")),
        p(&format!("/transactions/{transaction}")),
        p(&format!("/months/2026-10/categories/{category}")),
    ];
    let before = server.everything(&rich_months());

    // Nothing can be saved now: neither the plan's file nor its folder may be written.
    // A PATCH with no fields it recognises changes nothing (3.10), so there's nothing to
    // save and no reason for a 500 (15.10).
    let file = dir.file("Household.sqlite");
    chmod(&file, 0o444);
    chmod(dir.path(), 0o555);
    for path in &paths {
        for body in [json!({}), json!({"no_such_field": 1})] {
            let res = server.patch(path, &body);
            assert_status(
                &res,
                200,
                &format!("PATCH {path} {body} while the plan's file can't be written"),
            );
        }
    }
    chmod(dir.path(), 0o755);
    chmod(&file, 0o644);
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "after the PATCHes with no fields they recognise",
    );
}

// ---- 15.5 ----

#[test]
fn spec_15_5_folders_and_links_beside_plan_files_are_left_as_they_were() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    let before = server.everything(&rich_months());
    server.kill();

    // Folders and links whose names don't end in `.sqlite`, some with names a server might
    // pick for files of its own. 15.5 says they're all ignored, so each must still be there,
    // as it was, after every start.
    let elsewhere = dir.scratch().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("kept.txt"), b"outside the data directory").unwrap();
    let folders = [
        "Archive",
        ".cache",
        ".mybudget-scratch-photos",
        ".mybudget-scratch-",
        ".mybudget-write-check-mine",
        "Household.sqlite.d",
    ];
    for (i, name) in folders.iter().enumerate() {
        fs::create_dir(dir.file(name)).unwrap();
        if i % 2 == 0 {
            fs::write(dir.file(name).join("inside.txt"), format!("kept in {name}")).unwrap();
        }
    }
    fs::create_dir(dir.file("Archive/Household.sqlite")).unwrap();
    let links = [".mybudget-scratch-link", "Linked folder", ".hidden-link"];
    for name in links {
        std::os::unix::fs::symlink(&elsewhere, dir.file(name)).unwrap();
    }
    let files = [".mybudget-scratch-file", "readme"];
    for name in files {
        fs::write(dir.file(name), format!("the file {name}")).unwrap();
    }
    let names_before = dir.names();
    let inside_before: Vec<_> = folders
        .iter()
        .map(|name| folder_contents(&dir.file(name)))
        .collect();
    let elsewhere_before = folder_contents(&elsewhere);

    for start in ["the first start", "a start after a kill"] {
        server.restart();
        assert_same_data(
            &server.everything(&rich_months()),
            &before,
            &format!("{start} with folders and links beside the plan file"),
        );
        assert_eq!(
            dir.names(),
            names_before,
            "after {start}: the data directory's entries changed"
        );
        for (name, was) in folders.iter().zip(&inside_before) {
            let path = dir.file(name);
            assert!(
                fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()),
                "after {start}: the folder {name} is gone or isn't a folder"
            );
            assert_eq!(
                &folder_contents(&path),
                was,
                "after {start}: what the folder {name} holds changed"
            );
        }
        for name in links {
            let target = fs::read_link(dir.file(name));
            assert!(
                target.as_deref().is_ok_and(|t| t == elsewhere),
                "after {start}: the link {name} is gone or changed: {target:?}"
            );
        }
        for name in files {
            assert_eq!(
                read_bytes(dir.file(name)),
                format!("the file {name}").into_bytes(),
                "after {start}: the file {name} changed"
            );
        }
        assert_eq!(
            folder_contents(&elsewhere),
            elsewhere_before,
            "after {start}: the folder the links lead to changed"
        );
        server.kill();
    }
}

// ---- 15.9 ----

#[test]
fn spec_15_9_migrating_to_its_own_version_works_in_a_folder_it_cannot_write_in() {
    let dir = DataDir::new();
    let mut server = dir.start();
    build_rich_plan(&server, "Household");
    let before = server.everything(&rich_months());
    server.kill();

    // A copy of the plan file in a folder of its own, which nobody may write in. Migrating
    // a file to its own version changes nothing (15.9), so it has nothing to write, and
    // the command must succeed whether or not the file itself may be written.
    let locked = dir.scratch().join("locked");
    fs::create_dir(&locked).unwrap();
    let file = locked.join("Household.sqlite");
    copy_file(dir.file("Household.sqlite"), &file);
    let bytes = read_bytes(&file);
    chmod(&locked, 0o555);
    if fs::write(locked.join("probe"), b"x").is_ok() {
        panic!("test premise: files can still be made in a folder with mode 555");
    }
    for (what, mode) in [("a writable file", 0o644), ("a read-only file", 0o444)] {
        chmod(&file, mode);
        let finished = migrate(&file, LATEST);
        finished.assert_succeeded(&format!(
            "migrate {what} in a folder without write permission to its own version"
        ));
        assert!(
            read_bytes(&file) == bytes,
            "{what}: migrating to the file's own version changed it"
        );
        let finished = Launch::new()
            .current_dir(&locked)
            .args(["migrate", "Household.sqlite", LATEST])
            .run_unless_listening(EXIT_TIMEOUT);
        finished.assert_succeeded(&format!(
            "migrate {what} to its own version, given by a relative path from its folder, which \
             has no write permission"
        ));
        assert!(
            read_bytes(&file) == bytes,
            "{what}: migrating to the file's own version by a relative path changed it"
        );
        assert_eq!(
            list_names(&locked),
            vec!["Household.sqlite".to_owned()],
            "{what}: the folder's entries changed"
        );
    }

    // The migrated copy still holds the plan.
    chmod(&file, 0o644);
    chmod(&locked, 0o755);
    let other = DataDir::new();
    copy_file(&file, other.file("Household.sqlite"));
    let server = other.start();
    assert_same_data(
        &server.everything(&rich_months()),
        &before,
        "the copy after the migrations",
    );
}
