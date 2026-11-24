//! SPEC 18.1: today is `MYBUDGET_TODAY`, or the current date in the server's local time
//! zone.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::process::Command;

use mybudget_testsuite::*;

/// The current date in time zone `tz` (or the test's own), as `date` gives it.
fn local_date(tz: Option<&str>) -> String {
    let mut cmd = Command::new("date");
    cmd.arg("+%Y-%m-%d");
    if let Some(tz) = tz {
        cmd.env("TZ", tz);
    }
    let out = cmd.output().expect("running `date`");
    assert!(out.status.success(), "`date` failed: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// What the server takes as today, seen two ways: the date of an assignment it makes now
/// (18.2), and the `start_month` it gives a target set without one (18.3).
fn server_today(s: &Server) -> (String, String) {
    let plan = s.plan_id("Household");
    let group = id_of(&s.create_group(&plan, "Everyday"));
    let groceries = id_of(&s.create_category(&plan, &group, "Groceries"));
    s.assign(&plan, "2026-10", &groceries, 1000);
    let made = s.assignments(&plan, "2026-10", &groceries);
    assert_eq!(made.len(), 1, "one PATCH made {made:?}");
    let date = str_field(&made[0], "date");
    let category = s.set_target(
        &plan,
        &groceries,
        json!({"type": "set_aside", "amount": 1000}),
    );
    let start = str_field(&category["target"], "start_month");
    (date, start)
}

#[test]
fn spec_18_1_today_is_the_date_in_mybudget_today() {
    for today in ["2027-03-14", "2026-12-31", "2028-02-29"] {
        let s = Launch::new().today(today).start();
        let (date, start) = server_today(&s);
        assert_eq!(
            date, today,
            "an assignment's date with MYBUDGET_TODAY={today}"
        );
        assert_eq!(
            start,
            today[..7],
            "a new target's start_month with MYBUDGET_TODAY={today}"
        );
    }
}

#[test]
fn spec_18_1_the_first_and_last_dates_in_range_can_be_today() {
    for today in ["1900-01-01", "2999-12-31"] {
        let s = Launch::new().today(today).start();
        let (date, start) = server_today(&s);
        assert_eq!(
            date, today,
            "an assignment's date with MYBUDGET_TODAY={today}"
        );
        assert_eq!(
            start,
            today[..7],
            "a new target's start_month with MYBUDGET_TODAY={today}"
        );
    }
}

/// Starts servers with `launch` in the test's own time zone and in two far from UTC on
/// either side, and checks each takes the local date there as today. At any moment, at
/// least one of the two far zones has a date other than UTC's.
fn assert_today_is_local(launch: impl Fn() -> Launch, what: &str) {
    for tz in [None, Some("Pacific/Kiritimati"), Some("Pacific/Pago_Pago")] {
        let launch = match tz {
            Some(tz) => launch().env("TZ", tz),
            None => launch(),
        };
        let s = launch.start();
        let before = local_date(tz);
        let (date, start) = server_today(&s);
        let after = local_date(tz);
        assert!(
            date == before || date == after,
            "{what}, TZ {tz:?}: an assignment made now is dated {date}, but the local date \
             is {before} (or {after} just after)"
        );
        assert_eq!(
            start,
            date[..7],
            "{what}, TZ {tz:?}: a new target's start_month"
        );
    }
}

#[test]
fn spec_18_1_without_mybudget_today_today_is_the_local_date() {
    assert_today_is_local(|| Launch::new().without_today(), "MYBUDGET_TODAY unset");
}

#[test]
fn spec_18_1_an_empty_mybudget_today_means_the_local_date() {
    assert_today_is_local(|| Launch::new().today(""), "MYBUDGET_TODAY empty");
}

#[test]
fn spec_18_1_a_mybudget_today_that_is_not_a_date_stops_the_server() {
    for value in [
        "2026-02-30",
        "2026-13-01",
        "2026-11-00",
        "2026-11-5",
        "2026-1-05",
        "26-11-05",
        "20261105",
        "2026/11/05",
        "2026-11-05T00:00:00",
        "2026-11-05 ",
        " 2026-11-05",
        "+2026-11-05",
        "1899-12-31",
        "3000-01-01",
        "2026-11",
        "today",
        " ",
        "0",
    ] {
        let finished = Launch::new()
            .today(value)
            .run_unless_listening(EXIT_TIMEOUT);
        let what = format!("MYBUDGET_TODAY={value:?}");
        assert!(
            !finished.printed_listening(),
            "{what}: the server started listening ({:?})",
            finished.stdout
        );
        finished.assert_failed(&what);
    }
}

#[test]
fn spec_18_1_a_bad_mybudget_today_stops_the_server_with_mybudget_data_set() {
    let dir = DataDir::new();
    let s = dir.start();
    s.plan_id("Household");
    drop(s);
    let finished = dir
        .launch()
        .today("2026-02-29")
        .run_unless_listening(EXIT_TIMEOUT);
    assert!(
        !finished.printed_listening(),
        "the server started listening ({:?})",
        finished.stdout
    );
    finished.assert_failed("MYBUDGET_TODAY=2026-02-29 with MYBUDGET_DATA set");
}

#[test]
fn spec_18_1_a_mybudget_today_that_is_not_unicode_stops_the_server() {
    let finished = Launch::new()
        .today(OsStr::from_bytes(b"2026-11-0\xff"))
        .run_unless_listening(EXIT_TIMEOUT);
    assert!(
        !finished.printed_listening(),
        "the server started listening ({:?})",
        finished.stdout
    );
    finished.assert_failed("MYBUDGET_TODAY not Unicode");
}

#[test]
fn spec_18_1_transactions_count_whatever_their_date() {
    let s = Launch::new().today("2026-10-15").start();
    let b = CashBudget::new(&s);
    for (date, amount) in [
        ("2026-09-03", -1000),
        ("2026-10-15", -2000),
        ("2026-10-16", -4000),
        ("2027-05-20", -8000),
        ("2999-12-31", -16000),
    ] {
        b.txn(&s, &b.checking, date, amount, &b.groceries);
    }
    for (month, activity) in [
        ("2026-09", -1000),
        ("2026-10", -6000),
        ("2027-05", -8000),
        ("2999-12", -16000),
    ] {
        assert_eq!(
            b.entry(&s, month, &b.groceries)["activity"],
            json!(activity),
            "Groceries' activity in {month}, with today 2026-10-15"
        );
    }
    assert_eq!(
        s.balances(&b.plan, &b.checking.id),
        (-31000, 0, -31000),
        "Checking's balances"
    );
}
