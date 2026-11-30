//! Helpers for persistence (SPEC section 15): scratch and data directories, plan files,
//! `mybudget-server migrate`, and snapshots of everything a server serves.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::{Acct, Finished, Launch, Server, Value, assert_status, id_of, json, str_field};

/// How long `migrate`, and a server that should refuse to start, get to exit.
pub const EXIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The latest schema version the spec defines (15.8): 4, which holds pending imports and
/// file fingerprints (19.6).
pub const LATEST_VERSION: i64 = 4;

/// `LATEST_VERSION` as `migrate` takes it.
pub const LATEST: &str = "4";

/// A schema version newer than any the spec defines.
pub const NEWER_VERSION: i64 = LATEST_VERSION + 1;

static SCRATCH_COUNT: AtomicUsize = AtomicUsize::new(0);

/// A fresh, empty directory under the test's `TMPDIR`, removed with everything in it when
/// dropped (after giving back any permissions a test took away).
pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    pub fn new() -> Scratch {
        let base = std::env::temp_dir();
        loop {
            let n = SCRATCH_COUNT.fetch_add(1, Ordering::Relaxed);
            let path = base.join(format!("mybudget-test-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Scratch { path },
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("creating {}: {e}", path.display()),
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `rel` inside this directory.
    pub fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.path.join(rel)
    }
}

impl Default for Scratch {
    fn default() -> Scratch {
        Scratch::new()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        give_back_permissions(&self.path);
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn give_back_permissions(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                give_back_permissions(&entry.path());
            }
        }
    } else if meta.is_file() {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
}

/// Sets a file's or directory's permission bits.
pub fn chmod(path: impl AsRef<Path>, mode: u32) {
    let path = path.as_ref();
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|e| panic!("chmod {mode:o} {}: {e}", path.display()));
}

/// A data directory for `MYBUDGET_DATA`: `data` inside a fresh scratch directory. It
/// exists, empty, when this is made.
pub struct DataDir {
    scratch: Scratch,
    path: PathBuf,
}

impl Default for DataDir {
    fn default() -> DataDir {
        DataDir::new()
    }
}

impl DataDir {
    pub fn new() -> DataDir {
        let scratch = Scratch::new();
        let path = scratch.join("data");
        fs::create_dir(&path).unwrap_or_else(|e| panic!("creating {}: {e}", path.display()));
        DataDir { scratch, path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file `name` in the directory.
    pub fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The scratch directory holding this one, for other files a test needs.
    pub fn scratch(&self) -> &Scratch {
        &self.scratch
    }

    /// A server launch with `MYBUDGET_DATA` set to this directory.
    pub fn launch(&self) -> Launch {
        Launch::new().data(&self.path)
    }

    /// Starts a server on this directory.
    pub fn start(&self) -> Server {
        self.launch().start()
    }

    /// Starts a server on this directory with `MYBUDGET_TODAY` set to `today` (SPEC 18.1).
    pub fn start_on(&self, today: &str) -> Server {
        self.launch().today(today).start()
    }

    /// The names of everything in the directory, as the file system lists them, sorted.
    pub fn names(&self) -> Vec<String> {
        list_names(&self.path)
    }

    /// The names in the directory that end in `.sqlite`, sorted.
    pub fn sqlite_names(&self) -> Vec<String> {
        self.names()
            .into_iter()
            .filter(|n| n.ends_with(".sqlite"))
            .collect()
    }

    /// The `-journal`, `-wal` and `-shm` files beside the `.sqlite` files in the directory
    /// (SPEC 15.6).
    pub fn leftovers(&self) -> Vec<String> {
        self.names()
            .into_iter()
            .filter(|n| {
                ["-journal", "-wal", "-shm"].iter().any(|suffix| {
                    n.strip_suffix(suffix)
                        .is_some_and(|base| base.ends_with(".sqlite") && self.file(base).is_file())
                })
            })
            .collect()
    }

    /// Asserts that the directory holds exactly the `.sqlite` files `expected` (in any
    /// order), named exactly so.
    pub fn assert_files(&self, expected: &[&str], what: &str) {
        let mut want: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        want.sort();
        assert_eq!(
            self.sqlite_names(),
            want,
            "{what}: the data directory holds {:?}",
            self.names()
        );
    }

    /// Asserts that no `-journal`, `-wal` or `-shm` file is in the directory (SPEC 15.6).
    pub fn assert_no_leftovers(&self, what: &str) {
        assert_eq!(
            self.leftovers(),
            Vec::<String>::new(),
            "{what}: files left beside the plan files: {:?}",
            self.names()
        );
    }
}

/// The names of everything in `dir`, sorted.
pub fn list_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("listing {}: {e}", dir.display()))
        .map(|entry| {
            entry
                .expect("reading a directory entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The file name 15.2 gives a plan whose safe name clashes: `<safe> (<first 8 of id>).sqlite`.
pub fn suffixed(safe: &str, plan_id: &str) -> String {
    let prefix: String = plan_id.chars().take(8).collect();
    format!("{safe} ({prefix}).sqlite")
}

/// The file name 15.2 gives a plan when the name with the first 8 characters of its id is
/// taken too: `<safe> (<whole id>).sqlite`.
pub fn fully_suffixed(safe: &str, plan_id: &str) -> String {
    format!("{safe} ({plan_id}).sqlite")
}

/// Whether the file system `TMPDIR` is on treats the names `a` and `b` as the same file, as
/// case-insensitive ones do for names that differ only in case (SPEC 15.2).
pub fn same_file_name(a: &str, b: &str) -> bool {
    let probe = Scratch::new();
    fs::write(probe.join(a), b"probe").expect("writing a probe file");
    probe.join(b).exists()
}

/// Runs `mybudget-server migrate <file> <version>` (SPEC 15.9) with stdin `/dev/null`. If
/// it starts listening instead, it's killed at once (and the result shows the kill).
pub fn migrate(file: impl AsRef<OsStr>, version: &str) -> Finished {
    Launch::new()
        .args([OsStr::new("migrate"), file.as_ref(), OsStr::new(version)])
        .run_unless_listening(EXIT_TIMEOUT)
}

/// The bytes of the file at `path`.
pub fn read_bytes(path: impl AsRef<Path>) -> Vec<u8> {
    let path = path.as_ref();
    fs::read(path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()))
}

/// Copies the bytes of `from` to a new file `to`, whose modification time is now.
pub fn copy_file(from: impl AsRef<Path>, to: impl AsRef<Path>) {
    let (from, to) = (from.as_ref(), to.as_ref());
    let bytes = read_bytes(from);
    fs::write(to, bytes).unwrap_or_else(|e| panic!("writing {}: {e}", to.display()));
}

/// A read-only connection to a copy of an SQLite file, taken alone (without any file
/// beside it), so that looking can't change the original.
pub struct DbCopy {
    pub conn: rusqlite::Connection,
    _scratch: Scratch,
}

impl std::ops::Deref for DbCopy {
    type Target = rusqlite::Connection;
    fn deref(&self) -> &rusqlite::Connection {
        &self.conn
    }
}

/// Opens a copy of the SQLite file at `path` (see `DbCopy`).
pub fn open_copy(path: impl AsRef<Path>) -> DbCopy {
    let path = path.as_ref();
    let scratch = Scratch::new();
    let copy = scratch.join("copy.sqlite");
    copy_file(path, &copy);
    let conn =
        rusqlite::Connection::open_with_flags(&copy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("opening a copy of {} with SQLite: {e}", path.display()));
    DbCopy {
        conn,
        _scratch: scratch,
    }
}

/// SQLite's `user_version` of the file at `path` (SPEC 15.8).
pub fn user_version(path: impl AsRef<Path>) -> i64 {
    let path = path.as_ref();
    open_copy(path)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or_else(|e| panic!("reading user_version of {}: {e}", path.display()))
}

/// Whether SQLite's `integrity_check` passes on the file at `path`, taken alone.
pub fn integrity_ok(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    let result: String = open_copy(path)
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap_or_else(|e| panic!("checking {}: {e}", path.display()));
    result == "ok"
}

/// Sets `user_version` of the file at `path` in place. Only while no server runs on it.
pub fn set_user_version(path: impl AsRef<Path>, version: i64) {
    let path = path.as_ref();
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .unwrap_or_else(|e| panic!("opening {}: {e}", path.display()));
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .unwrap_or_else(|e| panic!("setting user_version of {}: {e}", path.display()));
    conn.close().expect("closing the connection");
}

/// Puts the SQLite file at `path` in WAL mode, which SQLite records in the file's header,
/// leaving no `-wal` or `-shm` file beside it. Only while no server runs on it.
pub fn set_wal_mode(path: impl AsRef<Path>) {
    let path = path.as_ref();
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
            .unwrap_or_else(|e| panic!("opening {}: {e}", path.display()));
    let mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap_or_else(|e| panic!("putting {} in WAL mode: {e}", path.display()));
    assert_eq!(mode, "wal", "{} isn't in WAL mode", path.display());
    conn.close().expect("closing the connection");
    for suffix in ["-wal", "-shm"] {
        let mut beside = path.as_os_str().to_owned();
        beside.push(suffix);
        assert!(
            !Path::new(&beside).exists(),
            "SQLite left {} behind",
            Path::new(&beside).display()
        );
    }
}

/// Makes a new SQLite database at `path` by running `sql`.
pub fn plant_sqlite(path: impl AsRef<Path>, sql: &str) {
    let path = path.as_ref();
    assert!(!path.exists(), "{} already exists", path.display());
    let conn = rusqlite::Connection::open(path)
        .unwrap_or_else(|e| panic!("creating {}: {e}", path.display()));
    conn.execute_batch(sql)
        .unwrap_or_else(|e| panic!("running SQL on {}: {e}", path.display()));
    conn.close().expect("closing the connection");
}

/// SQL for `plant_sqlite` that leaves an SQLite database with a header but no tables, and
/// `user_version` 0.
pub const BLANK_DATABASE: &str = "CREATE TABLE t (x); DROP TABLE t;";

/// Zeroes every page of the SQLite file at `path` after the first (which holds the start
/// of the schema), so reading any table fails.
pub fn zero_all_but_the_first_page(path: impl AsRef<Path>) {
    let path = path.as_ref();
    let mut bytes = read_bytes(path);
    let size = u16::from_be_bytes([bytes[16], bytes[17]]);
    let page = if size == 1 { 65536 } else { size as usize };
    assert!(
        bytes.len() > page,
        "test premise: {} has only one page",
        path.display()
    );
    bytes[page..].fill(0);
    fs::write(path, bytes).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
}

/// Zeroes the root page of every table in the SQLite file at `path` that has no row holding
/// the text `keep`, and of every index on such a table. The tables holding `keep` (such as
/// the one with the plan's name) can still be read; reading any other table fails. Returns
/// how many tables were broken, which is 0 if every table holds `keep`.
pub fn break_tables_without(path: impl AsRef<Path>, keep: &str) -> usize {
    use rusqlite::types::Value as Sql;
    let path = path.as_ref();
    let db = open_copy(path);
    let page_size: usize = db
        .query_row("PRAGMA page_size", [], |row| row.get::<_, i64>(0))
        .unwrap() as usize;
    let mut stmt = db
        .prepare("SELECT type, tbl_name, rootpage FROM sqlite_master WHERE rootpage > 0")
        .unwrap();
    let objects: Vec<(String, String, i64)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let holds_keep = |table: &str| {
        let mut stmt = db
            .prepare(&format!("SELECT * FROM \"{}\"", table.replace('"', "\"\"")))
            .unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..columns {
                if matches!(row.get::<_, Sql>(i).unwrap(), Sql::Text(t) if t == keep) {
                    return true;
                }
            }
        }
        false
    };
    let broken: Vec<&String> = objects
        .iter()
        .filter(|(ty, table, _)| ty == "table" && !holds_keep(table))
        .map(|(_, table, _)| table)
        .collect();
    let mut bytes = read_bytes(path);
    for (_, table, root) in &objects {
        if broken.contains(&table) {
            let start = (*root as usize - 1) * page_size;
            bytes[start..start + page_size].fill(0);
        }
    }
    fs::write(path, bytes).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
    broken.len()
}

/// Everything in the SQLite file at `path`, as text: its `user_version`, its schema, and
/// every table's rows (sorted). Two files with the same dump hold the same data.
pub fn dump(path: impl AsRef<Path>) -> String {
    use rusqlite::types::Value as Sql;
    let db = open_copy(path);
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    let mut out = format!("user_version {version}\n");
    let mut stmt = db
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    let schema: Vec<(String, String, String, Option<String>)> = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for (ty, name, table, sql) in &schema {
        out += &format!("{ty} {name} on {table}: {sql:?}\n");
    }
    for (ty, name, _, _) in &schema {
        if ty != "table" {
            continue;
        }
        let mut stmt = db
            .prepare(&format!("SELECT * FROM \"{}\"", name.replace('"', "\"\"")))
            .unwrap();
        let columns = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |row| {
                let values: Vec<Sql> =
                    (0..columns).map(|i| row.get(i)).collect::<Result<_, _>>()?;
                Ok(format!("{values:?}"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.sort();
        out += &format!("rows of {name}:\n");
        for row in rows {
            out += &format!("  {row}\n");
        }
    }
    out
}

/// Whether `id` is a version 4 UUID written in lowercase with hyphens (SPEC 3.5), such as
/// `3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37`.
pub fn is_lowercase_v4_uuid(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, &b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
        && bytes[14] == b'4'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

// ---------------------------------------------------------------------------
// Everything a server serves, to compare before and after a restart.

/// Every field sections 4 to 13, 16 and 18 name in a response (but not 17's `import`).
const KNOWN_FIELDS: [&str; 47] = [
    "target",
    "by_date",
    "start_month",
    "due",
    "underfunded",
    "uncategorized",
    "account_id",
    "date",
    "amount",
    "payee_id",
    "category_id",
    "memo",
    "cleared",
    "approved",
    "flag_color",
    "transfer_transaction_id",
    "subtransactions",
    "id",
    "name",
    "currency_code",
    "type",
    "on_budget",
    "closed",
    "note",
    "balance",
    "cleared_balance",
    "uncleared_balance",
    "transfer_payee_id",
    "payment_category_id",
    "transfer_account_id",
    "hidden",
    "internal",
    "categories",
    "group_id",
    "payment_account_id",
    "month",
    "income",
    "cash_advances",
    "assigned",
    "activity",
    "cash_overspending_last_month",
    "left_over_from_last_month",
    "assigned_in_future",
    "ready_to_assign",
    "available",
    "cash_overspending",
    "credit_overspending",
];

/// `value` with only the object fields sections 4 to 13 name, at every depth (responses
/// may carry others, SPEC 3.6).
pub fn known_fields(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| KNOWN_FIELDS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), known_fields(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(known_fields).collect()),
        other => other.clone(),
    }
}

/// The months from `first` to `last` (`YYYY-MM`), in order.
pub fn months_between(first: &str, last: &str) -> Vec<String> {
    let parse = |m: &str| m[..4].parse::<u32>().unwrap() * 12 + m[5..7].parse::<u32>().unwrap() - 1;
    (parse(first)..=parse(last))
        .map(|n| format!("{:04}-{:02}", n / 12, n % 12 + 1))
        .collect()
}

impl Server {
    /// `GET path`: its status and body (JSON with only the known fields, or text).
    fn fetch(&self, path: &str) -> Value {
        let res = self.get(path);
        let body = serde_json::from_slice::<Value>(&res.body)
            .map(|v| known_fields(&v))
            .unwrap_or_else(|_| json!(res.text()));
        json!({"status": res.status, "body": body})
    }

    /// Everything the server serves through the `GET`s sections 4 to 13 define: the plans,
    /// and for each, every list and every object in it, and `months` with every category's
    /// entry. Only the fields the spec names are kept.
    pub fn everything(&self, months: &[String]) -> Value {
        let plans = self.list("/plans");
        let mut each = serde_json::Map::new();
        for plan in &plans {
            let id = id_of(plan);
            each.insert(id.clone(), self.plan_everything(&id, months));
        }
        json!({"plans": known_fields(&Value::Array(plans)), "each": each})
    }

    /// Everything one plan serves (see `everything`).
    pub fn plan_everything(&self, plan: &str, months: &[String]) -> Value {
        let p = |rest: &str| format!("/plans/{plan}{rest}");
        let mut out = serde_json::Map::new();
        let mut by_id = serde_json::Map::new();
        out.insert("plan".into(), self.fetch(&p("")));
        for (kind, path) in [
            ("accounts", "/accounts"),
            ("payees", "/payees"),
            ("transactions", "/transactions"),
        ] {
            let items = self.list(&p(path));
            for item in &items {
                let id = id_of(item);
                by_id.insert(
                    format!("{kind} {id}"),
                    self.fetch(&p(&format!("{path}/{id}"))),
                );
            }
            out.insert(kind.into(), known_fields(&Value::Array(items)));
        }
        let groups = self.groups(plan);
        for group in &groups {
            let gid = id_of(group);
            by_id.insert(
                format!("group {gid}"),
                self.fetch(&p(&format!("/category_groups/{gid}"))),
            );
            for category in group["categories"].as_array().cloned().unwrap_or_default() {
                let cid = id_of(&category);
                by_id.insert(
                    format!("category {cid}"),
                    self.fetch(&p(&format!("/categories/{cid}"))),
                );
            }
        }
        out.insert("categories".into(), known_fields(&Value::Array(groups)));
        for month in months {
            let m = self.fetch(&p(&format!("/months/{month}")));
            for entry in m["body"]["categories"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let cid = entry["category_id"].as_str().unwrap_or("").to_owned();
                by_id.insert(
                    format!("entry {month} {cid}"),
                    self.fetch(&p(&format!("/months/{month}/categories/{cid}"))),
                );
            }
            out.insert(format!("month {month}"), m);
        }
        out.insert("by id".into(), Value::Object(by_id));
        Value::Object(out)
    }
}

/// Asserts that two snapshots (from `Server::everything`) are equal, naming the first
/// place they differ.
pub fn assert_same_data(after: &Value, before: &Value, what: &str) {
    if let Some(d) = first_difference(after, before, "") {
        panic!("{what}: the data changed: {d}");
    }
}

fn first_difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in y {
                match x.get(k) {
                    None => return Some(format!("{at}.{k} is missing (was {v})")),
                    Some(w) => {
                        if let Some(d) = first_difference(w, v, &format!("{at}.{k}")) {
                            return Some(d);
                        }
                    }
                }
            }
            x.keys()
                .find(|k| !y.contains_key(*k))
                .map(|k| format!("{at}.{k} is new: {}", x[k]))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (w, v)) in x.iter().zip(y).enumerate() {
                if let Some(d) = first_difference(w, v, &format!("{at}[{i}]")) {
                    return Some(d);
                }
            }
            (x.len() != y.len()).then(|| format!("{at} has {} items, was {}", x.len(), y.len()))
        }
        _ => (a != b).then(|| format!("{at} is {a}, was {b}")),
    }
}

/// The months `build_rich_plan`'s data touches, with some either side.
pub fn rich_months() -> Vec<String> {
    months_between("2026-08", "2027-02")
}

/// Builds, in a new plan named `name`, every kind of data sections 4 to 13 define: a
/// changed currency; accounts of every type, with and without starting balances and
/// notes, one closed, one renamed and one deleted; payees made directly and by name, one
/// renamed and one deleted; groups and categories hidden, renamed, moved, noted and
/// deleted (with and without `reassign_to`); assignments in several months, one negative;
/// ordinary transactions with every field set, transfers of every kind, splits, edits and
/// deletions. Returns the plan's id.
pub fn build_rich_plan(server: &Server, name: &str) -> String {
    let plan = server.plan_id(name);
    let p = |rest: &str| format!("/plans/{plan}{rest}");
    server.patch_ok(&p(""), &json!({"currency_code": "EUR"}));

    let account = |body: Value| server.create_account(&plan, &body);
    let checking = account(
        json!({"name": "Checking", "type": "checking", "starting_balance": 3000000,
                                  "starting_date": "2026-10-01", "note": "main account"}),
    );
    let savings = account(json!({"name": "Savings", "type": "savings"}));
    let wallet = account(
        json!({"name": "Wallet", "type": "cash", "starting_balance": 50000, "starting_date": "2026-09-30"}),
    );
    let visa = account(
        json!({"name": "Visa", "type": "creditCard", "starting_balance": -200000, "starting_date": "2026-10-01"}),
    );
    let line = account(json!({"name": "Credit Line", "type": "lineOfCredit"}));
    let house = account(
        json!({"name": "House", "type": "otherAsset", "starting_balance": 300000000, "starting_date": "2026-10-01"}),
    );
    let mortgage = account(
        json!({"name": "Mortgage", "type": "otherLiability", "starting_balance": -250000000,
                                  "starting_date": "2026-10-02", "note": null}),
    );
    let old = account(json!({"name": "Old", "type": "checking"}));
    server.patch_ok(
        &p(&format!("/accounts/{}", id_of(&old))),
        &json!({"closed": true, "note": "closed in 2026"}),
    );
    server.patch_ok(
        &p(&format!("/accounts/{}", id_of(&visa))),
        &json!({"name": "Visa Gold"}),
    );
    let temp_card = account(json!({"name": "Temp Card", "type": "creditCard"}));
    server.assign(
        &plan,
        "2026-10",
        &str_field(&temp_card, "payment_category_id"),
        1000,
    );
    assert_status(
        &server.delete(&p(&format!("/accounts/{}", id_of(&temp_card)))),
        204,
        "DELETE Temp Card",
    );

    let shop = id_of(&server.create_payee(&plan, "Corner Shop"));
    server.patch_ok(
        &p(&format!("/payees/{shop}")),
        &json!({"name": "Corner Shop Ltd"}),
    );
    let gone = id_of(&server.create_payee(&plan, "Gone"));
    assert_status(
        &server.delete(&p(&format!("/payees/{gone}"))),
        204,
        "DELETE payee Gone",
    );

    let bills = id_of(&server.create_group(&plan, "Bills"));
    let everyday = id_of(&server.create_group(&plan, "Everyday"));
    let spare = id_of(&server.create_group(&plan, "Spare"));
    let fun = id_of(&server.create_group(&plan, "Leisure"));
    server.patch_ok(
        &p(&format!("/category_groups/{fun}")),
        &json!({"name": "Fun"}),
    );
    server.patch_ok(
        &p(&format!("/category_groups/{bills}")),
        &json!({"hidden": true}),
    );
    let rent = id_of(&server.create(
        &p("/categories"),
        &json!({"group_id": bills, "name": "Rent", "note": "due on the 1st"}),
    ));
    let groceries = id_of(&server.create_category(&plan, &everyday, "Groceries"));
    let dining = id_of(&server.create_category(&plan, &everyday, "Dining"));
    let household = id_of(&server.create_category(&plan, &everyday, "Household"));
    server.patch_ok(
        &p(&format!("/categories/{household}")),
        &json!({"hidden": true, "name": "Home"}),
    );
    let gifts = id_of(&server.create_category(&plan, &fun, "Gifts"));
    // Dining moves to the end of Bills, after Rent.
    server.patch_ok(
        &p(&format!("/categories/{dining}")),
        &json!({"group_id": bills}),
    );
    let merge = id_of(&server.create_category(&plan, &spare, "Merge"));
    let temp = id_of(&server.create_category(&plan, &spare, "Temp"));
    let visa_payment = str_field(&visa, "payment_category_id");
    server.patch_ok(
        &p(&format!("/categories/{visa_payment}")),
        &json!({"note": "pay in full", "hidden": true}),
    );

    for (month, category, amount) in [
        ("2026-10", &groceries, 400000),
        ("2026-10", &rent, 1200000),
        ("2026-10", &dining, 50000),
        ("2026-10", &visa_payment, 200000),
        ("2026-10", &merge, 20000),
        ("2026-10", &temp, 10000),
        ("2026-11", &rent, 1200000),
        ("2026-11", &groceries, -5000),
        ("2026-12", &gifts, 7000),
        ("2027-01", &merge, 3000),
    ] {
        server.assign(&plan, month, category, amount);
    }

    let txn = |body: Value| server.create_transaction(&plan, &body);
    let checking = Acct::from(&checking);
    let savings = Acct::from(&savings);
    let wallet = Acct::from(&wallet);
    let visa = Acct::from(&visa);
    let line = Acct::from(&line);
    let house = Acct::from(&house);
    let mortgage = Acct::from(&mortgage);
    txn(
        json!({"account_id": checking.id, "date": "2026-10-15", "amount": 1800000, "payee_name": "Employer",
               "category_id": "ready_to_assign"}),
    );
    txn(
        json!({"account_id": checking.id, "date": "2026-10-04", "amount": -120000, "payee_id": shop,
               "category_id": groceries, "memo": "weekly shop", "cleared": "cleared", "flag_color": "green"}),
    );
    txn(
        json!({"account_id": checking.id, "date": "2026-10-04", "amount": -1000, "payee_name": "Corner Shop Ltd",
               "category_id": household, "approved": false, "flag_color": "purple", "cleared": "reconciled"}),
    );
    txn(
        json!({"account_id": checking.id, "date": "2026-10-11", "amount": -80000, "category_id": dining, "memo": ""}),
    );
    txn(
        json!({"account_id": visa.id, "date": "2026-10-05", "amount": -100000, "category_id": groceries, "flag_color": "red"}),
    );
    txn(
        json!({"account_id": visa.id, "date": "2026-11-03", "amount": 30000, "category_id": groceries}),
    );
    txn(
        json!({"account_id": line.id, "date": "2026-10-07", "amount": 2500, "category_id": "ready_to_assign"}),
    );
    let save = txn(
        json!({"account_id": checking.id, "date": "2026-10-05", "amount": -500000, "payee_id": savings.payee,
                          "memo": "save"}),
    );
    server.patch_transaction_ok(
        &plan,
        &str_field(&save, "transfer_transaction_id"),
        &json!({"memo": "from checking", "flag_color": "blue", "cleared": "cleared"}),
    );
    txn(
        json!({"account_id": checking.id, "date": "2026-10-20", "amount": -200000, "payee_id": visa.payee}),
    );
    // Wallet takes 20.00 from the credit line: a cash advance.
    txn(
        json!({"account_id": wallet.id, "date": "2026-10-21", "amount": 20000, "payee_id": line.payee}),
    );
    txn(
        json!({"account_id": house.id, "date": "2026-10-22", "amount": 100000, "payee_id": checking.payee,
               "category_id": household}),
    );
    txn(
        json!({"account_id": house.id, "date": "2026-10-23", "amount": -5000, "flag_color": "orange"}),
    );
    txn(
        json!({"account_id": mortgage.id, "date": "2026-10-23", "amount": 7000, "payee_id": house.payee}),
    );
    txn(
        json!({"account_id": checking.id, "date": "2026-10-06", "amount": -90000, "payee_name": "Megastore",
               "subtransactions": [{"amount": -60000, "category_id": groceries},
                                   {"amount": -30000, "category_id": merge, "memo": "light bulbs"},
                                   {"amount": 0, "category_id": "ready_to_assign"}]}),
    );
    let resplit = txn(
        json!({"account_id": wallet.id, "date": "2026-10-08", "amount": -6000,
                             "subtransactions": [{"amount": -6000, "category_id": dining}]}),
    );
    server.patch_transaction_ok(
        &plan,
        &id_of(&resplit),
        &json!({"subtransactions": [{"amount": -2000, "category_id": gifts, "memo": "card"},
                                    {"amount": -4000, "category_id": dining}]}),
    );
    txn(
        json!({"account_id": wallet.id, "date": "2026-10-09", "amount": -4000, "category_id": merge}),
    );
    // Created last, then moved to a date that has older transactions.
    let moved = txn(
        json!({"account_id": checking.id, "date": "2026-10-30", "amount": -3000, "category_id": gifts}),
    );
    server.patch_transaction_ok(
        &plan,
        &id_of(&moved),
        &json!({"date": "2026-10-04", "memo": "moved"}),
    );
    let dropped = txn(
        json!({"account_id": savings.id, "date": "2026-10-12", "amount": -1, "category_id": gifts}),
    );
    assert_status(
        &server.delete_transaction(&plan, &id_of(&dropped)),
        204,
        "DELETE transaction",
    );
    // A transfer that stops being one.
    let undone = txn(
        json!({"account_id": savings.id, "date": "2026-10-13", "amount": -2500, "payee_id": wallet.payee}),
    );
    server.patch_transaction_ok(
        &plan,
        &id_of(&undone),
        &json!({"payee_name": "Bank", "category_id": rent}),
    );

    let res = server.delete(&p(&format!("/categories/{merge}?reassign_to={groceries}")));
    assert_status(&res, 204, "DELETE Merge reassigning to Groceries");
    assert_status(
        &server.delete(&p(&format!("/categories/{temp}"))),
        204,
        "DELETE Temp",
    );
    assert_status(
        &server.delete(&p(&format!("/category_groups/{spare}"))),
        204,
        "DELETE Spare",
    );
    plan
}

/// Checks of the harness itself, against SQLite and the spec's examples. The judge runs
/// only `tests/`, so these never count for or against the server.
#[cfg(test)]
mod harness_checks {
    use super::*;

    fn planted(scratch: &Scratch) -> PathBuf {
        let path = scratch.join("db.sqlite");
        let mut sql = String::from(
            "CREATE TABLE a (x TEXT); CREATE TABLE b (y INTEGER PRIMARY KEY, z BLOB);",
        );
        for i in 0..200 {
            sql += &format!(
                "INSERT INTO a VALUES ('{}'); INSERT INTO b (z) VALUES (x'00ff{:02x}');",
                "row ".repeat(20),
                i % 256
            );
        }
        plant_sqlite(&path, &sql);
        path
    }

    #[test]
    fn sqlite_helpers_see_what_sqlite_wrote() {
        let scratch = Scratch::new();
        let path = planted(&scratch);
        assert_eq!(user_version(&path), 0);
        assert!(integrity_ok(&path));
        let before = dump(&path);
        assert!(
            before.contains("rows of a:") && before.contains("rows of b:"),
            "{before}"
        );
        set_user_version(&path, 7);
        assert_eq!(user_version(&path), 7);
        let after = dump(&path);
        assert_ne!(before, after);
        assert_eq!(
            before.lines().skip(1).collect::<Vec<_>>(),
            after.lines().skip(1).collect::<Vec<_>>()
        );
        assert!(
            list_names(scratch.path()) == vec!["db.sqlite"],
            "{:?}",
            list_names(scratch.path())
        );
    }

    #[test]
    fn user_versions_below_1_and_blank_databases() {
        let scratch = Scratch::new();
        let path = planted(&scratch);
        for version in [0, -1, i32::MIN as i64] {
            set_user_version(&path, version);
            assert_eq!(user_version(&path), version);
        }
        let blank = scratch.join("blank.sqlite");
        plant_sqlite(&blank, BLANK_DATABASE);
        assert!(
            !read_bytes(&blank).is_empty(),
            "a blank database has a header"
        );
        assert_eq!(user_version(&blank), 0);
        assert!(integrity_ok(&blank));
        assert!(!dump(&blank).contains("table "), "{}", dump(&blank));
    }

    #[test]
    fn zeroed_pages_make_every_table_unreadable() {
        let scratch = Scratch::new();
        let path = planted(&scratch);
        zero_all_but_the_first_page(&path);
        let db = open_copy(&path);
        for table in ["a", "b"] {
            let read = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get::<_, i64>(0)
            });
            assert!(read.is_err(), "table {table} was still readable: {read:?}");
        }
    }

    #[test]
    fn wal_mode_is_kept_in_the_header_alone() {
        let scratch = Scratch::new();
        let path = planted(&scratch);
        let before = dump(&path);
        assert_eq!(&read_bytes(&path)[18..20], [1, 1]);
        set_wal_mode(&path);
        assert_eq!(&read_bytes(&path)[18..20], [2, 2], "the header's WAL bytes");
        assert_eq!(list_names(scratch.path()), vec!["db.sqlite"]);
        assert_eq!(dump(&path), before);
    }

    #[test]
    fn breaking_tables_leaves_only_those_holding_the_text() {
        let scratch = Scratch::new();
        let path = scratch.join("db.sqlite");
        let mut sql = String::from(
            "CREATE TABLE plan (id TEXT PRIMARY KEY, name TEXT);
             INSERT INTO plan VALUES ('p1', 'Household');
             CREATE TABLE item (id INTEGER PRIMARY KEY, name TEXT UNIQUE);
             CREATE INDEX item_name ON item (name);
             CREATE TABLE empty (x);",
        );
        for i in 0..500 {
            sql += &format!(
                "INSERT INTO item (name) VALUES ('item {i} {}');",
                "x".repeat(50)
            );
        }
        plant_sqlite(&path, &sql);
        assert_eq!(break_tables_without(&path, "Household"), 2);
        let db = open_copy(&path);
        let name: String = db
            .query_row("SELECT name FROM plan WHERE id = 'p1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(name, "Household");
        for query in [
            "SELECT count(*) FROM item",
            "SELECT count(*) FROM item WHERE name = 'item 3'",
            "SELECT count(*) FROM empty",
        ] {
            let read = db.query_row(query, [], |row| row.get::<_, i64>(0));
            assert!(read.is_err(), "{query} still worked: {read:?}");
        }
    }

    #[test]
    fn the_specs_example_names_and_ids() {
        assert!(is_lowercase_v4_uuid("3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"));
        assert!(!is_lowercase_v4_uuid(
            "3F9A2C1E-7B4D-4E8A-9C2F-1D6B5A8E0F37"
        ));
        assert!(
            !is_lowercase_v4_uuid("3f9a2c1e-7b4d-1e8a-9c2f-1d6b5a8e0f37"),
            "version 1"
        );
        assert!(
            !is_lowercase_v4_uuid("3f9a2c1e-7b4d-4e8a-7c2f-1d6b5a8e0f37"),
            "not the RFC variant"
        );
        assert!(!is_lowercase_v4_uuid("3f9a2c1e7b4d4e8a9c2f1d6b5a8e0f37"));
        assert_eq!(
            suffixed("Household", "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"),
            "Household (3f9a2c1e).sqlite"
        );
        assert_eq!(
            fully_suffixed("Household", "3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37"),
            "Household (3f9a2c1e-7b4d-4e8a-9c2f-1d6b5a8e0f37).sqlite"
        );
        assert_eq!(
            months_between("2026-11", "2027-02"),
            vec!["2026-11", "2026-12", "2027-01", "2027-02"]
        );
    }

    #[test]
    fn leftovers_are_only_files_beside_plan_files() {
        let dir = DataDir::new();
        for name in [
            "A.sqlite",
            "A.sqlite-journal",
            "B.sqlite-wal",
            "notes-shm",
            "A.sqlite-shm",
        ] {
            fs::write(dir.file(name), b"").unwrap();
        }
        assert_eq!(dir.leftovers(), vec!["A.sqlite-journal", "A.sqlite-shm"]);
    }
}
