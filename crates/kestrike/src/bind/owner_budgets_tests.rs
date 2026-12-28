use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::fixture::Fixture;
use super::host::Host;
use super::owner_budgets::{BudgetsRefusal, OwnerBudgets, TABLE_LOCK};
use super::replay_control;

const A: &str = "/etc/kestrike-owner/a.conf";
const B: &str = "/etc/kestrike-owner/b.conf";
const C: &str = "/etc/kestrike-owner/c.conf";

fn host(meminfo: &str) -> (Fixture, PathBuf) {
    let fixture = Fixture::new(512);
    fs::write(fixture.host.proc.join("meminfo"), meminfo).unwrap();
    let locks = fixture.device_locks();
    (fixture, locks)
}

fn enter(
    host: &Host,
    locks: &Path,
    owner: &str,
    bytes: u64,
) -> Result<OwnerBudgets, BudgetsRefusal> {
    OwnerBudgets::enter(host, locks, Path::new(owner), bytes)
}

fn names(locks: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(locks)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The table lock must serialize the budget check and entry creation: each request of 5,000 bytes fits
/// alone, but their sum of 10,000 bytes exceeds `MemTotal` (8,192 bytes).
#[test]
fn of_two_starts_at_once_on_a_host_that_holds_one_the_second_is_refused_with_both_sums() {
    let (fixture, locks) = host("MemTotal: 8 kB\nMemAvailable: 8 kB\n");
    let (host, table) = (&fixture.host, locks.as_path());
    let (go, gone) = mpsc::channel::<()>();
    let (answer, answered) = mpsc::channel::<()>();
    let (first, second) = thread::scope(|scope| {
        let second = scope.spawn(move || {
            gone.recv().expect("the first start stands behind its sum");
            let second = enter(host, table, B, 5_000);
            let _ = answer.send(());
            second
        });
        let first = scope.spawn(move || {
            let _act = replay_control::ahead_of("budgetsSummed", move || {
                go.send(()).expect("the second start waits for this one");
                let _ = answered.recv_timeout(Duration::from_millis(200));
            });
            enter(host, table, A, 5_000)
        });
        (first.join().unwrap(), second.join().unwrap())
    });
    let refusal = second.expect_err(
        "a start that reads the table outside the first one's lock, or that holds each start to its own \
         bytes, admits the second",
    );
    let _first = first.expect("a host of 8,192 bytes holds one owner of 5,000");
    assert_eq!(
        refusal.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 10000 bytes the budgets of its owners \
             admit: {A} 5000 bytes, this start's {B} 5000 bytes"
        ),
    );
    assert!(matches!(refusal, BudgetsRefusal::Over { host: 8_192, .. }));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
}

#[test]
fn a_sum_at_the_host_s_memory_is_admitted_and_one_byte_above_it_is_refused() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let _a = enter(&fixture.host, &locks, A, 4_096).expect("half of the host's memory");
    let _b = enter(&fixture.host, &locks, B, 4_096).expect("a sum at the host's memory");
    let refused = enter(&fixture.host, &locks, C, 1).expect_err("a sum of 8,193 bytes");
    assert_eq!(
        refused.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 8193 bytes the budgets of its owners \
             admit: {A} 4096 bytes, {B} 4096 bytes, this start's {C} 1 bytes"
        ),
    );
    assert_eq!(names(&locks), ["budgets.0", "budgets.1", TABLE_LOCK]);
    let lines =
        ["budgets.0", "budgets.1"].map(|name| fs::read_to_string(locks.join(name)).unwrap());
    assert_eq!(lines, [format!("4096 {A}\n"), format!("4096 {B}\n")]);
}

#[test]
fn an_ended_owner_s_entry_stands_until_the_next_start_removes_it_and_counts_nothing() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    let refused = enter(&fixture.host, &locks, B, 5_000).expect_err("beside a running owner");
    assert!(matches!(refused, BudgetsRefusal::Over { .. }), "{refused}");
    drop(a);
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    let line = |name: &str| fs::read_to_string(locks.join(name)).unwrap();
    assert_eq!(line("budgets.0"), format!("5000 {A}\n"));
    let b = enter(&fixture.host, &locks, B, 5_000)
        .expect("a start that counts an entry whose owner ended refuses this one");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    assert_eq!(line("budgets.0"), format!("5000 {B}\n"));
    drop(b);
    fs::write(locks.join("budgets.0"), "5000").unwrap();
    fs::write(locks.join("budgets.7"), b"\xff").unwrap();
    let _c = enter(&fixture.host, &locks, C, 8_192)
        .expect("a start that reads an unlocked entry refuses its text or counts its bytes");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    assert_eq!(line("budgets.0"), format!("8192 {C}\n"));
}

fn kind(refused: BudgetsRefusal) -> (&'static str, ErrorKind) {
    match refused {
        BudgetsRefusal::Memory(failed) => ("memory", failed.kind()),
        BudgetsRefusal::Table(failed) => ("table", failed.kind()),
        BudgetsRefusal::Over { .. } => ("over", ErrorKind::Other),
    }
}

#[test]
fn a_host_whose_memtotal_does_not_read_is_refused_ahead_of_the_directory() {
    let fixture = Fixture::new(512);
    let locks = fixture.device_locks();
    let absent = enter(&fixture.host, &locks, A, 1).expect_err("no meminfo");
    assert_eq!(kind(absent), ("memory", ErrorKind::NotFound));
    fs::write(fixture.host.proc.join("meminfo"), "MemAvailable: 8 kB\n").unwrap();
    let other = enter(&fixture.host, &locks, A, 1).expect_err("no MemTotal line");
    assert_eq!(
        kind(other),
        ("memory", ErrorKind::InvalidData),
        "a start that takes the available memory for the host's admits this one"
    );
    assert!(!locks.exists());
}

/// A locked entry represents a running owner, so admission rejects the start if the entry is malformed.
#[test]
fn a_locked_entry_of_another_text_than_one_line_refuses_the_start() {
    let long = format!("1 {}\n", "a".repeat(4_096));
    let rows: [(&str, &[u8]); 14] = [
        ("an empty entry, which a reader of zero bytes admits", b""),
        ("no line feed", b"1 /a"),
        ("a leading zero", b"01 /a\n"),
        ("a sign", b"+1 /a\n"),
        ("no name", b"1\n"),
        ("an empty name", b"1 \n"),
        (
            "two lines, which a first-line reader admits",
            b"1 /a\n1 /b\n",
        ),
        ("a control byte in the name", b"1 /a\t\n"),
        ("bytes above u64", b"18446744073709551616 /a\n"),
        ("a byte outside UTF-8", b"1 /a\xff\n"),
        ("a line above the entry's bound", long.as_bytes()),
        ("a third line", b"1 /a\n/h\n/i\n"),
        ("a held directory with no line feed", b"1 /a\n/h"),
        (
            "a held directory spelled otherwise than its escape",
            b"1 /a\n/h\\x41\n",
        ),
    ];
    for (row, text) in rows {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let _a = enter(&fixture.host, &locks, A, 1).expect("the first owner");
        fs::write(locks.join("budgets.0"), text).unwrap();
        let refused = enter(&fixture.host, &locks, B, 1).expect_err(row);
        assert_eq!(kind(refused), ("table", ErrorKind::InvalidData), "{row}");
        assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK], "{row}");
    }
}

#[test]
fn a_start_waits_for_the_table_s_lock_up_to_its_bound() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    drop(enter(&fixture.host, &locks, A, 1).expect("the start that makes the lock's entry"));
    let held = File::options()
        .write(true)
        .open(locks.join(TABLE_LOCK))
        .unwrap();
    held.lock().unwrap();
    let bound = Duration::from_millis(50);
    let refused = OwnerBudgets::enter_within(&fixture.host, &locks, Path::new(B), 1, bound)
        .expect_err("a start that reads the table beside the lock's holder is admitted");
    assert_eq!(kind(refused), ("table", ErrorKind::TimedOut));
    drop(held);
    let _b = enter(&fixture.host, &locks, B, 1).expect("the lock is free");
}

#[test]
fn an_owner_s_name_is_escaped_into_one_line_and_an_empty_or_overlong_one_is_refused() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    for owner in [String::new(), format!("/{}", "a".repeat(4_096))] {
        let refused = enter(&fixture.host, &locks, &owner, 1).expect_err("no line of the table");
        assert_eq!(kind(refused), ("table", ErrorKind::InvalidInput));
    }
    assert!(!locks.exists());
    let owner = Path::new(OsStr::from_bytes(b"/etc/a\nb \xff.conf"));
    let _kept = OwnerBudgets::enter(&fixture.host, &locks, owner, 7).expect("a name of any bytes");
    assert_eq!(
        fs::read(locks.join("budgets.0")).unwrap(),
        b"7 /etc/a\\nb \\xff.conf\n"
    );
    let refused = enter(&fixture.host, &locks, B, 8_192).expect_err("a sum of 8,199 bytes");
    assert_eq!(
        refused.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 8199 bytes the budgets of its owners \
             admit: /etc/a\\nb \\xff.conf 7 bytes, this start's {B} 8192 bytes"
        ),
    );
}

#[test]
fn an_ended_owner_s_entry_counts_while_its_directory_holds_a_file_and_goes_with_the_last_file() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-held");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = start.directory().unwrap();
    let owner = dir.path().parent().unwrap().display().to_string();
    let entry = || fs::read_to_string(locks.join("budgets.0")).unwrap();
    assert_eq!(entry(), format!("5000 {A}\n{owner}\n"));
    let again = scratch.lock.held_start(scratch.pool()).unwrap();
    again.directory().unwrap();
    assert_eq!(
        entry(),
        format!("5000 {A}\n{owner}\n"),
        "one directory an entry"
    );
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();

    drop(a);
    let refused =
        enter(&fixture.host, &locks, B, 5_000).expect_err("the ended owner's files stand");
    assert_eq!(
        refused.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 10000 bytes the budgets of its owners \
             admit: {A} (ended, its files stand under {owner}) 5000 bytes, this start's {B} 5000 bytes"
        ),
    );
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    let beside =
        enter(&fixture.host, &locks, B, 3_000).expect("a start that fits beside what stands");
    assert_eq!(names(&locks), ["budgets.0", "budgets.1", TABLE_LOCK]);
    drop(beside);

    dir.clear_released().unwrap();
    let _b = enter(&fixture.host, &locks, B, 5_000)
        .expect("no file stands, so the entry counts nothing");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    assert_eq!(entry(), format!("5000 {B}\n"));
}

#[test]
fn an_ended_owner_s_entry_whose_directory_does_not_read_counts() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    drop(a);
    // A file where the owner's directory is named: its listing fails with another error than a missing entry.
    let unread = locks.join("unread");
    fs::write(&unread, b"").unwrap();
    fs::write(
        locks.join("budgets.0"),
        format!("5000 {A}\n{}\n", unread.display()),
    )
    .unwrap();
    let refused = enter(&fixture.host, &locks, B, 5_000).expect_err("an unread directory counts");
    assert!(matches!(refused, BudgetsRefusal::Over { .. }), "{refused}");
    fs::write(
        locks.join("budgets.0"),
        format!("5000 {A}\n{}\n", locks.join("gone").display()),
    )
    .unwrap();
    let _b =
        enter(&fixture.host, &locks, B, 5_000).expect("a directory that is gone holds nothing");
}
