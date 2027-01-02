use std::cell::RefCell;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::fixture::{Fixture, owner_dir};
use super::host::Host;
use super::owner_budgets::{
    BudgetsRefusal, Counted, NodePages, OwnerBudgets, Seating, Short, TABLE_LOCK, share,
};
use super::replay_control;

const A: &str = "/etc/kestrike-owner/a.conf";
const B: &str = "/etc/kestrike-owner/b.conf";
const C: &str = "/etc/kestrike-owner/c.conf";
const CONTROLLER: &str = "0000:00:1f.0";
const D: &str = "/etc/kestrike-owner/d.conf";
const E: &str = "/etc/kestrike-owner/e.conf";

/// `AWAY` lies outside every test's `permitted` set.
const AWAY: u32 = 64;

/// One byte below three 2 MiB hugepages: an arena of this length maps three pages.
const ARENA: u64 = 3 * (2 << 20) - 1;

fn host(meminfo: &str) -> (Fixture, PathBuf) {
    let fixture = Fixture::new(512);
    fs::write(fixture.host.proc.join("meminfo"), meminfo).unwrap();
    // The cases judge a host on which VFIO runs with an IOMMU, where a start lays no list of its pages. The case of the
    // pool's sum sets the other mode itself.
    let mode = "module/vfio/parameters/enable_unsafe_noiommu_mode";
    fs::write(fixture.host.sys.join(mode), "N\n").unwrap();
    let locks = fixture.device_locks();
    (fixture, locks)
}

fn unbound(_: u32) -> io::Result<Option<io::Error>> {
    Ok(None)
}

fn seated(
    host: &Host,
    locks: &Path,
    owner: &str,
    permitted: &[u32],
    controller: Option<&str>,
) -> Result<OwnerBudgets, BudgetsRefusal> {
    let seating = Seating {
        permitted,
        standing: AWAY,
        controller,
        arena: ARENA,
        checks: 0,
        bind: &unbound,
    };
    OwnerBudgets::enter(host, locks, Path::new(owner), 1, &seating)
}

fn enter(
    host: &Host,
    locks: &Path,
    owner: &str,
    bytes: u64,
) -> Result<OwnerBudgets, BudgetsRefusal> {
    let seating = Seating {
        permitted: &[0, 1, 2, 3],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &unbound,
    };
    OwnerBudgets::enter(host, locks, Path::new(owner), bytes, &seating)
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
    assert_eq!(
        lines,
        [format!("4096 \"3\" {A}\n"), format!("4096 \"2\" {B}\n")]
    );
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
    assert_eq!(line("budgets.0"), format!("5000 \"3\" {A}\n"));
    let b = enter(&fixture.host, &locks, B, 5_000)
        .expect("a start that counts an entry whose owner ended refuses this one");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    assert_eq!(line("budgets.0"), format!("5000 \"3\" {B}\n"));
    drop(b);
    fs::write(locks.join("budgets.0"), "5000").unwrap();
    fs::write(locks.join("budgets.7"), b"\xff").unwrap();
    let _c = enter(&fixture.host, &locks, C, 8_192)
        .expect("a start that reads an unlocked entry refuses its text or counts its bytes");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    assert_eq!(line("budgets.0"), format!("8192 \"3\" {C}\n"));
}

fn kind(refused: BudgetsRefusal) -> (&'static str, ErrorKind) {
    match refused {
        BudgetsRefusal::Memory(failed) => ("memory", failed.kind()),
        BudgetsRefusal::Table { failed, .. } => ("table", failed.kind()),
        BudgetsRefusal::Over { .. } => ("over", ErrorKind::Other),
        BudgetsRefusal::Processors { .. } => ("processors", ErrorKind::Other),
        BudgetsRefusal::Bind { failed, .. } => ("bind", failed.kind()),
        BudgetsRefusal::Kept { .. } => ("kept", ErrorKind::Other),
        BudgetsRefusal::Owners { .. } => ("owners", ErrorKind::Other),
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
    let rows: [(&str, &[u8]); 17] = [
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
        ("a processor that is no number", b"1 \"x\" /a\n"),
        ("a processor with a leading zero", b"1 \"01\" /a\n"),
        ("a processor with no closing quote", b"1 \"1 /a\n"),
        ("no space behind the processor", b"1 \"1\"/a\n"),
        ("a processor above u32", b"1 \"4294967296\" /a\n"),
        ("no name behind the processor", b"1 \"1\" \n"),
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
    let seating = Seating {
        permitted: &[0, 1],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &unbound,
    };
    let waited = OwnerBudgets::enter_within(
        &fixture.host,
        &locks,
        Path::new(B),
        1,
        &seating,
        None,
        bound,
    );
    let refused =
        waited.expect_err("a start that reads the table beside the lock's holder is admitted");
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
    let unaddressed = seated(&fixture.host, &locks, A, &[0, 1], Some("../1f.0"));
    let unaddressed = unaddressed.expect_err("a controller under no PCI address");
    assert_eq!(kind(unaddressed), ("table", ErrorKind::InvalidInput));
    assert!(!locks.exists());
    let owner = Path::new(OsStr::from_bytes(b"/etc/a\nb \xff.conf"));
    let seating = Seating {
        permitted: &[0, 1, 2, 3],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &unbound,
    };
    let kept = OwnerBudgets::enter(&fixture.host, &locks, owner, 7, &seating);
    let _kept = kept.expect("a name of any bytes");
    assert_eq!(
        fs::read(locks.join("budgets.0")).unwrap(),
        b"7 \"3\" /etc/a\\nb \\xff.conf\n"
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
fn a_processor_stands_on_the_one_node_that_its_sysfs_directory_lists() {
    let fixture = Fixture::new(512);
    let host = &fixture.host;
    let listed = |processor: u32, entries: &[&str]| {
        let directory = format!("devices/system/cpu/cpu{processor}");
        for entry in entries {
            fs::create_dir_all(host.sys.join(&directory).join(entry)).unwrap();
        }
        super::node_of(host, processor)
    };
    assert_eq!(listed(5, &["node1", "topology"]), Some(1));
    assert_eq!(listed(6, &["node0"]), Some(0));
    assert_eq!(listed(7, &["node0", "node1"]), None);
    assert_eq!(listed(8, &["topology", "node01"]), None);
    assert_eq!(listed(9, &[]), None);
}

fn topology(host: &Host, nodes: &[(u32, &[u32])]) {
    for (node, processors) in nodes {
        for processor in *processors {
            let entry = format!("devices/system/cpu/cpu{processor}/node{node}");
            fs::create_dir_all(host.sys.join(entry)).unwrap();
        }
    }
}

fn controller(host: &Host, stated: Option<&str>) {
    let function = host.pci(CONTROLLER);
    fs::create_dir_all(&function).unwrap();
    if let Some(stated) = stated {
        fs::write(function.join("numa_node"), stated).unwrap();
    }
}

fn seat_line(place: &str, recovery: &[u32]) -> String {
    format!(
        "the owner takes {place}; its recovery runs on processors {recovery:?}, and an owner that starts \
         later can take one of them"
    )
}

#[test]
fn of_two_starts_at_once_each_takes_a_processor_of_its_own() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let (host, table) = (&fixture.host, locks.as_path());
    let (go, gone) = mpsc::channel::<()>();
    let (answer, answered) = mpsc::channel::<()>();
    let (first, second) = thread::scope(|scope| {
        let second = scope.spawn(move || {
            gone.recv()
                .expect("the first start stands behind its choice");
            let second = seated(host, table, B, &[0, 1, 2, 3], None);
            let _ = answer.send(());
            second
        });
        let first = scope.spawn(move || {
            let _act = replay_control::ahead_of("budgetsSummed", move || {
                go.send(()).expect("the second start waits for this one");
                let _ = answered.recv_timeout(Duration::from_millis(200));
            });
            seated(host, table, A, &[0, 1, 2, 3], None)
        });
        (first.join().unwrap(), second.join().unwrap())
    });
    let first = first.expect("the first of four processors");
    let second = second.expect("three processors are free");
    let seats = [first.seat(), second.seat()];
    assert_eq!(
        seats.map(|seat| (seat.processor(), seat.recovery().to_vec())),
        [(3, vec![0, 1, 2]), (2, vec![0, 1])],
        "a start that chooses outside the table's lock, or that reads no processor of a locked entry, takes \
         the first start's processor or keeps it for its recovery"
    );
    let lines =
        ["budgets.0", "budgets.1"].map(|name| fs::read_to_string(locks.join(name)).unwrap());
    assert_eq!(lines, [format!("1 \"3\" {A}\n"), format!("1 \"2\" {B}\n")]);
}

fn pages(host: &Host, node: u32, free: &str) {
    let pool = format!("devices/system/node/node{node}/hugepages/hugepages-2048kB");
    let pool = host.sys.join(pool);
    fs::create_dir_all(&pool).unwrap();
    fs::write(pool.join("free_hugepages"), free).unwrap();
}

fn apart(wanted: u32) -> String {
    format!(
        "the owner's processor stands apart from node {wanted}, the node of the controller {CONTROLLER}: the \
         start takes the node whose running owners' entries hold the fewest bytes, and passes over a node \
         with no free processor or with fewer free 2 MiB hugepages than its arena maps"
    )
}

#[test]
fn a_start_takes_the_node_whose_running_owners_hold_the_fewest_bytes_and_its_controller_s_node_at_a_tie()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1, 2]), (1, &[3, 4, 5])]);
    controller(host, Some("0\n"));
    let taken = |owner: &str| {
        let permitted = [0, 1, 2, 3, 4, 5];
        let entry = seated(host, &locks, owner, &permitted, Some(CONTROLLER));
        let entry = entry.expect("two free processors or more");
        let seat = entry.seat().clone();
        (entry, seat)
    };
    let (_a, a) = taken(A);
    assert_eq!(
        (a.processor(), a.node(), a.recovery()),
        (2, Some(0), &[0, 1, 3, 4, 5][..]),
        "a start that reads no node of its controller takes processor 5 of node 1"
    );
    assert_eq!(
        a.said(),
        [seat_line("processor 2 of node 0", &[0, 1, 3, 4, 5])]
    );
    let (_b, b) = taken(B);
    assert_eq!(
        (b.processor(), b.node(), b.recovery()),
        (5, Some(1), &[0, 1, 3, 4][..]),
        "a start that takes its controller's node whatever its siblings' entries hold takes processor 1"
    );
    assert_eq!(
        b.said(),
        [seat_line("processor 5 of node 1", &[0, 1, 3, 4]), apart(0)]
    );
    let (_c, c) = taken(C);
    assert_eq!((c.processor(), c.said().len()), (1, 1));
    let (_d, d) = taken(D);
    assert_eq!(
        (d.processor(), d.node(), d.recovery()),
        (4, Some(1), &[0, 3][..])
    );
    assert_eq!(
        d.said(),
        [seat_line("processor 4 of node 1", &[0, 3]), apart(0)]
    );
}

#[test]
fn eight_starts_with_drives_of_one_node_stand_four_on_each_of_two_nodes_and_pass_over_a_node_short_of_the_arena_s_hugepages()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted: Vec<u32> = (0..16).collect();
    topology(host, &[(0, &permitted[..8]), (1, &permitted[8..])]);
    controller(host, Some("0\n"));
    let mut entries = Vec::new();
    let mut taken = |at: usize| {
        let owner = format!("/etc/kestrike-owner/{at}.conf");
        let entry = seated(host, &locks, &owner, &permitted, Some(CONTROLLER));
        let entry = entry.expect("a free processor");
        let seat = (entry.seat().processor(), entry.seat().node());
        entries.push(entry);
        seat
    };
    let seats: Vec<(u32, Option<u32>)> = (0..8).map(&mut taken).collect();
    let (low, high) = (Some(0), Some(1));
    assert_eq!(
        seats,
        [
            (7, low),
            (15, high),
            (6, low),
            (14, high),
            (5, low),
            (13, high),
            (4, low),
            (12, high)
        ],
        "a start that takes its controller's node whatever its siblings' entries hold puts the eight \
         owners on node 0"
    );
    pages(host, 0, "2\n");
    pages(host, 1, "3\n");
    assert_eq!(
        taken(8),
        (11, high),
        "at four owners a node, a start that reads no hugepage count, that passes over a node at 0 free \
         pages alone or that rounds its arena down to two pages takes its controller's node 0, whose 2 \
         free pages are fewer than the 3 its arena maps"
    );
    pages(host, 1, "2\n");
    assert_eq!(
        taken(9),
        (3, low),
        "where no node holds the arena's pages the start takes the node whose entries hold the fewest bytes"
    );
    pages(host, 0, "x\n");
    pages(host, 1, "64\n");
    assert_eq!(
        taken(10),
        (2, low),
        "a count that does not read passes over no node: at five owners a node, the controller's"
    );
}

#[test]
fn a_start_weighs_a_node_by_the_bytes_of_its_entries_and_not_by_their_number() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1, 2, 3]), (1, &[4, 5, 6, 7])]);
    controller(host, Some("0\n"));
    let mut entries = Vec::new();
    let mut taken = |owner: &str, bytes: u64| {
        let seating = Seating {
            permitted: &[0, 1, 2, 3, 4, 5, 6, 7],
            standing: AWAY,
            controller: Some(CONTROLLER),
            arena: ARENA,
            checks: 0,
            bind: &unbound,
        };
        let entry = OwnerBudgets::enter(host, &locks, Path::new(owner), bytes, &seating);
        let entry = entry.expect("a free processor");
        let seat = (entry.seat().processor(), entry.seat().node());
        entries.push(entry);
        seat
    };
    assert_eq!(taken(A, 10), (3, Some(0)));
    assert_eq!(taken(B, 3), (7, Some(1)));
    assert_eq!(
        taken(C, 1),
        (6, Some(1)),
        "node 0's one entry holds 10 bytes and node 1's one entry 3: a start that counts the entries of \
         a node takes its controller's node 0"
    );
    assert_eq!(taken(D, 20), (5, Some(1)));
    assert_eq!(
        taken(E, 1),
        (2, Some(0)),
        "node 0's one entry holds 10 bytes and node 1's three hold 24"
    );
}

#[test]
fn a_locked_entry_that_names_no_processor_counts_its_bytes_for_node_0() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1]), (1, &[2, 3])]);
    controller(host, Some("0\n"));
    drop(enter(host, &locks, A, 1).expect("the start that makes the directory"));
    fs::write(locks.join("budgets.0"), format!("2 {A}\n")).unwrap();
    let earlier = File::options()
        .write(true)
        .open(locks.join("budgets.0"))
        .unwrap();
    earlier.lock().unwrap();
    let mut entries = Vec::new();
    let mut taken = |owner: &str| {
        let entry = seated(host, &locks, owner, &[0, 1, 2, 3], Some(CONTROLLER));
        let entry = entry.expect("a free processor");
        let seat = (entry.seat().processor(), entry.seat().node());
        entries.push(entry);
        seat
    };
    assert_eq!(
        taken(B),
        (3, Some(1)),
        "a start that counts the 2 bytes of an entry with no processor for no node reads both nodes at \
         0 bytes and takes its controller's node 0"
    );
    assert_eq!(
        taken(C),
        (2, Some(1)),
        "node 0 holds the earlier entry's 2 bytes and node 1 one byte"
    );
    assert_eq!(
        taken(D),
        (1, Some(0)),
        "at 2 bytes a node the controller's node decides"
    );
    drop(earlier);
}

#[test]
fn the_change_of_each_node_s_free_hugepages_between_two_readings_is_one_line() {
    let (fixture, _locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let none = NodePages::read(host);
    assert_eq!(
        none.fall(&none),
        "the free 2 MiB hugepages across the bring-up: no node states a count"
    );
    pages(host, 0, "64\n");
    pages(host, 1, "16\n");
    pages(host, 2, "x\n");
    let ahead = NodePages::read(host);
    pages(host, 0, "43\n");
    pages(host, 1, "18\n");
    pages(host, 3, "5\n");
    let behind = NodePages::read(host);
    assert_eq!(
        ahead.fall(&behind),
        "the free 2 MiB hugepages across the bring-up: node 0 fell by 21 to 43, node 1 rose by 2 to 18, node 3 \
         read once",
        "a line that takes the later count from the earlier one, that leaves out a node one reading names, \
         or that names node 2, whose count reads in neither"
    );
}

#[test]
fn a_controller_or_a_processor_with_no_single_stated_node_stands_on_no_node() {
    let unstated = [
        None,
        Some("-1\n"),
        Some("x\n"),
        Some("01\n"),
        Some("0\n0\n"),
    ];
    for stated in unstated {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let host = &fixture.host;
        topology(host, &[(0, &[0, 1]), (1, &[2, 3])]);
        controller(host, stated);
        let entry = seated(host, &locks, A, &[0, 1, 2, 3], Some(CONTROLLER));
        let entry = entry.expect("four free processors");
        assert_eq!(
            entry.seat().said(),
            [seat_line("processor 3 of node 1", &[0, 1, 2])],
            "{stated:?}: a start that reads this text as node 0 takes processor 1"
        );
    }
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1, 3]), (1, &[3])]);
    controller(host, Some("0\n"));
    let near = seated(host, &locks, A, &[0, 1, 2, 3], Some(CONTROLLER)).expect("node 0");
    assert_eq!((near.seat().processor(), near.seat().node()), (1, Some(0)));
    let far = seated(host, &locks, B, &[0, 2, 3], None).expect("three free processors");
    assert_eq!(
        far.seat().said(),
        [seat_line(
            "processor 3, for which the host states no node",
            &[0, 2]
        )],
        "a start that takes the first of two stated nodes places this owner's memory on node 0 or node 1"
    );
}

fn unseated(permitted: usize, free: usize, held: &str, owner: &str) -> String {
    format!(
        "this start's permitted processors number {permitted} and the host's running owners leave {free} of \
         them free, where a start takes one free processor for its owner and a second permitted one for its \
         recovery:{held} this start's {owner} holds none"
    )
}

#[test]
fn a_start_takes_the_processor_its_thread_stands_on_where_it_is_free_and_on_the_controller_s_node()
{
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1, 2]), (1, &[3, 4, 5])]);
    controller(host, Some("1\n"));
    let stood = |owner: &str, standing: u32, controller: Option<&str>| {
        let seating = Seating {
            permitted: &[0, 1, 2, 3, 4, 5],
            standing,
            controller,
            arena: ARENA,
            checks: 0,
            bind: &unbound,
        };
        let entry = OwnerBudgets::enter(host, &locks, Path::new(owner), 1, &seating);
        let entry = entry.expect("two free processors or more");
        let seat = entry.seat().clone();
        (entry, seat)
    };
    let (_a, a) = stood(A, 1, None);
    assert_eq!(
        (a.processor(), a.node(), a.recovery()),
        (1, Some(0), &[0, 2, 3, 4, 5][..]),
        "a start that takes the highest free processor whatever its thread stands on takes processor 5"
    );
    let (_b, b) = stood(B, 1, None);
    assert_eq!(
        (b.processor(), b.recovery()),
        (5, &[0, 2, 3, 4][..]),
        "a start that takes its thread's processor from a running owner shares processor 1"
    );
    let (_c, c) = stood(C, 3, Some(CONTROLLER));
    assert_eq!((c.processor(), c.recovery()), (3, &[0, 2, 4][..]));
    let (_d, d) = stood(D, 2, Some(CONTROLLER));
    assert_eq!(
        (d.processor(), d.node(), d.recovery()),
        (2, Some(0), &[0, 4][..]),
        "node 0's entries hold one byte and node 1's two: a start that takes its controller's node \
         whatever its siblings' entries hold takes processor 4"
    );
    assert_eq!(
        d.said(),
        [seat_line("processor 2 of node 0", &[0, 4]), apart(1)]
    );
    let (_e, e) = stood(E, 0, Some(CONTROLLER));
    assert_eq!(
        e.processor(),
        4,
        "at two bytes a node, a start that keeps its thread's processor on another node than its \
         controller's takes processor 0"
    );
    assert_eq!(e.said(), [seat_line("processor 4 of node 1", &[0])]);
}

#[test]
fn of_eight_starts_on_eight_processors_the_eighth_takes_the_last_free_one_and_recovers_on_its_siblings()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4, 5, 6, 7];
    topology(host, &[(0, &permitted)]);
    let owner = |at: usize| format!("/etc/kestrike-owner/{at}.conf");
    let mut entries = Vec::new();
    for at in 0..7 {
        let entry = seated(host, &locks, &owner(at), &permitted, None);
        entries.push(entry.expect("two free processors or more"));
    }
    let seats = entries.iter().map(|entry| entry.seat());
    let seats: Vec<(u32, &[u32])> = seats
        .map(|seat| (seat.processor(), seat.recovery()))
        .collect();
    assert_eq!(seats[0], (7, &[0, 1, 2, 3, 4, 5, 6][..]));
    assert_eq!(seats[6], (1, &[0][..]));
    let eighth = seated(host, &locks, &owner(7), &permitted, None).expect(
        "a start that asks for two free processors leaves the eighth owner's shard unserved",
    );
    assert_eq!(
        (eighth.seat().processor(), eighth.seat().recovery()),
        (0, &[1, 2, 3, 4, 5, 6, 7][..])
    );
    assert_eq!(
        eighth.seat().said(),
        [
            "the owner takes processor 0 of node 0, the last free one of its 8 permitted processors; its \
          recovery runs on processors [1, 2, 3, 4, 5, 6, 7], which running owners hold"
        ]
    );
    let ninth = seated(host, &locks, &owner(8), &permitted, None).expect_err("no free processor");
    let held: String = (0..8)
        .map(|at| format!(" {} holds processor {},", owner(at), 7 - at))
        .collect();
    assert_eq!(ninth.to_string(), unseated(8, 0, &held, &owner(8)));
    assert_eq!(names(&locks).len(), 9, "eight entries and the table's lock");
}

#[test]
fn a_start_that_no_free_processor_meets_or_that_is_permitted_one_is_refused_with_the_owners_names()
{
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let first = &fixture.host;
    let _a = seated(first, &locks, A, &[0, 1], None).expect("processor 1");
    let _b = seated(first, &locks, B, &[0, 1], None).expect("processor 0, the last free one");
    let bound = RefCell::new(Vec::new());
    let bind = |processor: u32| {
        bound.borrow_mut().push(processor);
        Ok(None)
    };
    let seating = Seating {
        permitted: &[1, 0, 1],
        standing: 1,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &bind,
    };
    let refused = OwnerBudgets::enter(first, &locks, Path::new(C), 1, &seating);
    let refused = refused.expect_err("a start that takes a running owner's processor");
    assert_eq!(
        refused.to_string(),
        unseated(
            2,
            0,
            &format!(" {A} holds processor 1, {B} holds processor 0,"),
            C
        ),
    );
    assert_eq!(kind(refused), ("processors", ErrorKind::Other));
    assert!(bound.borrow().is_empty(), "a refused start binds no thread");
    assert_eq!(names(&locks), ["budgets.0", "budgets.1", TABLE_LOCK]);
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let alone = seated(&fixture.host, &locks, A, &[7], None);
    let alone = alone.expect_err("a start with no second processor for its recovery");
    assert_eq!(alone.to_string(), unseated(1, 1, "", A));
    let none = seated(&fixture.host, &locks, A, &[], None).expect_err("no processor");
    assert_eq!(none.to_string(), unseated(0, 0, "", A));
    assert_eq!(names(&locks), [TABLE_LOCK]);
}

/// The host states 192 processors on two nodes, as an instance of 192 vCPUs lists them: each node holds 48
/// processors below 96 and their 48 siblings from 96 on. The thread stands on processor 191, which the native
/// environment takes as no core. A start that takes the highest free processor takes 191, and the environment
/// refuses it.
#[test]
fn a_start_permitted_192_processors_takes_one_below_the_environment_s_limit_and_recovers_on_the_rest()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let limit = spdk_sys::RTE_MAX_LCORE;
    let node =
        |first: u32| -> Vec<u32> { (first..first + 48).chain(first + 96..first + 144).collect() };
    topology(host, &[(0, &node(0)), (1, &node(48))]);
    let permitted: Vec<u32> = (0..192).collect();
    let bound = RefCell::new(Vec::new());
    let bind = |processor: u32| {
        bound.borrow_mut().push(processor);
        Ok(None)
    };
    let start = |owner: &str| {
        let seating = Seating {
            permitted: &permitted,
            standing: 191,
            controller: None,
            arena: ARENA,
            checks: 0,
            bind: &bind,
        };
        OwnerBudgets::enter(host, &locks, Path::new(owner), 1, &seating)
    };
    let a = start(A).expect("processors below the limit are free");
    let b = start(B).expect("processors below the limit are free");
    let seats = [&a, &b].map(|entry| (entry.seat().processor(), entry.seat().node()));
    assert_eq!(limit, 128);
    assert_eq!(
        seats,
        [(127, Some(0)), (95, Some(1))],
        "the highest processor below {limit} of the node whose owners hold the fewest bytes"
    );
    assert_eq!(*bound.borrow(), [127, 95]);
    let rest = |held: &[u32]| -> Vec<u32> { (0..192).filter(|at| !held.contains(at)).collect() };
    assert_eq!(a.seat().recovery(), rest(&[127]));
    assert_eq!(b.seat().recovery(), rest(&[127, 95]));
}

#[test]
fn a_start_whose_free_processors_all_lie_at_or_above_the_environment_s_limit_is_refused_with_the_limit()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted: Vec<u32> = (127..192).collect();
    let above = &permitted[1..];
    let refused = |permitted: usize, free: usize, held: &str, owner: &str| {
        unseated(permitted, free, held, owner).replacen(
            "for its recovery:",
            "for its recovery: none of the free ones lies below 128, the native environment's limit on a \
             core's number, and an owner's processor lies below it;",
            1,
        )
    };
    let alone = seated(host, &locks, A, above, None).expect_err("no processor below the limit");
    assert_eq!(alone.to_string(), refused(64, 64, "", A));
    assert_eq!(
        names(&locks),
        [TABLE_LOCK],
        "a refused start leaves no entry"
    );
    let first = seated(host, &locks, A, &permitted, None).expect("processor 127 is free");
    assert_eq!(
        (first.seat().processor(), first.seat().recovery()),
        (127, above)
    );
    let second = seated(host, &locks, B, &permitted, None).expect_err("127 is held");
    let held = format!(" {A} holds processor 127,");
    assert_eq!(second.to_string(), refused(65, 64, &held, B));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
}

#[test]
fn a_locked_entry_that_names_no_processor_counts_its_bytes_and_the_start_says_its_processor_is_unknown()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    drop(enter(host, &locks, A, 1).expect("the start that makes the directory"));
    fs::write(locks.join("budgets.0"), format!("5000 {A}\n")).unwrap();
    let earlier = File::options()
        .write(true)
        .open(locks.join("budgets.0"))
        .unwrap();
    earlier.lock().unwrap();
    let over = enter(host, &locks, B, 5_000).expect_err("a sum of 10,000 bytes");
    assert!(matches!(over, BudgetsRefusal::Over { .. }), "{over}");
    let b = seated(host, &locks, B, &[0, 1, 2], None).expect("three free processors");
    assert_eq!(b.seat().processor(), 2);
    assert_eq!(
        b.seat().said()[1..],
        [format!(
            "the running owner {A} holds a processor its entry does not name: this start knows the named \
             processors alone and can take that one"
        )],
        "a start that refuses an entry with no processor, or that passes it over, says nothing of it"
    );
    let running = OwnerBudgets::counted(&locks).expect("the table reads");
    let listed = |name: &str, bytes, processor| Counted {
        name: name.to_owned(),
        bytes,
        processor,
        ended: false,
    };
    assert_eq!(running, [listed(A, 5_000, None), listed(B, 1, Some(2))]);
    let refused = seated(host, &locks, C, &[2], None).expect_err("no free processor");
    let held = format!(" {A} holds a processor its entry does not name, {B} holds processor 2,");
    assert_eq!(refused.to_string(), unseated(1, 0, &held, C));
    drop(earlier);
    let absent = OwnerBudgets::counted(&locks.join("absent")).expect("no directory");
    assert_eq!(absent, []);
    assert!(!locks.join("absent").exists());
}

#[test]
fn the_bind_runs_under_the_table_s_lock_ahead_of_the_entry_and_a_refused_bind_leaves_no_entry() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    drop(enter(host, &locks, A, 1).expect("the start that makes the lock's entry"));
    let seen = RefCell::new(Vec::new());
    let bind = |processor: u32| {
        let lock = File::options().write(true).open(locks.join(TABLE_LOCK))?;
        let held = matches!(lock.try_lock(), Err(TryLockError::WouldBlock));
        seen.borrow_mut().push((processor, held, names(&locks)));
        Ok(None)
    };
    let seating = Seating {
        permitted: &[4, 9],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &bind,
    };
    let over = OwnerBudgets::enter(host, &locks, Path::new(A), 9_000, &seating);
    assert!(matches!(over, Err(BudgetsRefusal::Over { .. })));
    assert!(seen.borrow().is_empty(), "a refused start binds no thread");
    let a = OwnerBudgets::enter(host, &locks, Path::new(A), 1, &seating).expect("two processors");
    assert_eq!(a.seat().processor(), 9);
    assert_eq!(
        *seen.borrow(),
        [(9, true, vec![TABLE_LOCK.to_owned()])],
        "a start that binds behind its entry or outside the table's lock"
    );
    let refusing = Seating {
        permitted: &[0, 1, 2],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &|_| Err(io::Error::from(ErrorKind::PermissionDenied)),
    };
    let refused = OwnerBudgets::enter(host, &locks, Path::new(B), 1, &refusing);
    let refused = refused.expect_err("a bind the kernel refuses");
    assert_eq!(
        refused.to_string(),
        "the bind to processor 2: permission denied"
    );
    assert_eq!(kind(refused), ("bind", ErrorKind::PermissionDenied));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
}

#[test]
fn a_bind_whose_memory_policy_the_kernel_refused_seats_the_owner_and_its_seat_says_the_refusal_once()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let seating = Seating {
        permitted: &[0, 1],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &|_| Ok(Some(io::Error::from_raw_os_error(libc::EPERM))),
    };
    let a = OwnerBudgets::enter(host, &locks, Path::new(A), 1, &seating);
    let a = a.expect("a start whose memory policy the kernel refused");
    assert_eq!(a.seat().processor(), 1);
    assert_eq!(
        a.seat().said()[1..],
        [
            "the owner's thread keeps the memory policy it had: the kernel refused MPOL_LOCAL (Operation \
             not permitted (os error 1)); the start goes on, and where kernel.numa_balancing is on the \
             kernel walks this owner's memory on its threads"
        ],
        "a start that says nothing of a refused memory policy, or says it twice"
    );
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    let b = seated(host, &locks, B, &[0, 1], None).expect("the last free processor");
    assert_eq!(b.seat().processor(), 0);
    assert_eq!(
        b.seat().said().len(),
        1,
        "a memory policy the kernel took adds a line: {:?}",
        b.seat().said()
    );
}

#[test]
fn a_refusal_of_the_table_names_the_lock_directory_and_the_entry_that_failed() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let kernel = &fixture.host;
    drop(enter(kernel, &locks, A, 1).expect("the start that makes the directory"));
    fs::create_dir(locks.join("budgets.5")).unwrap();
    let refused = enter(kernel, &locks, B, 1).expect_err("an entry that is a directory");
    let table = format!("the host's table of owner budgets in {}", locks.display());
    let words = refused.to_string();
    assert!(
        words.starts_with(&format!("{table}, entry budgets.5: ")),
        "{words}"
    );
    fs::remove_dir(locks.join("budgets.5")).unwrap();
    let taken = locks.join("budgets.0");
    let act = replay_control::ahead_of("budgetsSummed", move || fs::write(&taken, "").unwrap());
    let refused = enter(kernel, &locks, B, 1).expect_err("an entry at the start's own number");
    drop(act);
    assert_eq!(
        refused.to_string(),
        format!("{table}, entry budgets.0: File exists (os error 17)"),
        "a refusal that carries the error alone names no entry and no directory"
    );
    assert_eq!(kind(refused), ("table", ErrorKind::AlreadyExists));
    let unnamed = enter(kernel, &locks, "", 1).expect_err("an empty name");
    assert_eq!(
        unnamed.to_string(),
        format!("{table}: the owner's name is empty or its line exceeds 4096 bytes")
    );
}

#[test]
fn an_ended_owner_s_entry_counts_its_bytes_while_its_files_stand_and_holds_no_processor() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-held");
    let a = enter(&fixture.host, &locks, A, 1_000).expect("the first owner");
    assert_eq!(a.seat().processor(), 3);
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = start.directory().unwrap();
    let owner = dir.path().display().to_string();
    let entry = || fs::read_to_string(locks.join("budgets.0")).unwrap();
    let beside = || fs::read_to_string(locks.join("budgets.0.held")).unwrap();
    assert_eq!(entry(), format!("1000 \"3\" {A}\n"), "an entry is one line");
    assert_eq!(beside(), format!("{owner}\n"), "the start's own directory");
    let again = scratch.lock.held_start(scratch.pool()).unwrap();
    let second = again.directory().map(|dir| dir.path().to_owned());
    let refused = second.expect_err("an entry names one start's directory");
    assert_eq!(refused.kind(), ErrorKind::InvalidInput, "{refused}");
    let mut stood: Vec<PathBuf> = fs::read_dir(dir.path().parent().unwrap())
        .unwrap()
        .map(|start| start.unwrap().path())
        .collect();
    stood.sort();
    assert_eq!(
        stood,
        [scratch.held.path(), dir.path()],
        "the directory of the refused start is removed"
    );
    assert_eq!(beside(), format!("{owner}\n"), "one directory an entry");
    assert_eq!(
        names(&locks),
        ["budgets.0", "budgets.0.held", TABLE_LOCK],
        "one file beside an entry"
    );
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    // The table is full of processors but for the first owner's.
    let others: Vec<OwnerBudgets> = [B, C, D]
        .iter()
        .map(|other| enter(&fixture.host, &locks, other, 1).expect("a processor each"))
        .collect();
    let held: Vec<u32> = others
        .iter()
        .map(|other| other.seat().processor())
        .collect();
    assert_eq!(held, [2, 1, 0]);

    drop(a);
    let over = enter(&fixture.host, &locks, E, 7_190).expect_err("the ended owner's bytes count");
    let said = over.to_string();
    let counted = format!("{A} (ended, its files stand under {owner}) 1000 bytes");
    assert!(
        matches!(over, BudgetsRefusal::Over { .. }) && said.contains(&counted),
        "{said}"
    );
    let running = OwnerBudgets::counted(&locks).unwrap();
    let listed: Vec<(&str, bool)> = running
        .iter()
        .map(|counted| (counted.name.as_str(), counted.ended))
        .collect();
    let ended = format!("{A} (ended, its files stand under {owner})");
    let all = [(ended.as_str(), true), (B, false), (C, false), (D, false)];
    assert_eq!(
        listed, all,
        "an ended owner whose files stand is listed as ended"
    );

    let restart = Seating {
        permitted: &[0, 1, 2, 3],
        standing: 3,
        controller: None,
        arena: ARENA,
        checks: 0,
        bind: &unbound,
    };
    let restarted = OwnerBudgets::enter(&fixture.host, &locks, Path::new(A), 1_000, &restart)
        .expect("the ended owner's processor reads free, so its restart takes its standing one");
    assert_eq!(restarted.seat().processor(), 3);
    drop((restarted, others));

    dir.clear_released().unwrap();
    let _b = enter(&fixture.host, &locks, B, 8_192)
        .expect("no file stands, so the entry counts nothing");
    assert_eq!(
        names(&locks),
        ["budgets.0", TABLE_LOCK],
        "the ended owner's entry and the file beside it are gone"
    );
}

#[test]
fn an_ended_owner_s_entry_whose_directory_does_not_read_counts() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    drop(a);
    let unread = locks.join("unread");
    fs::write(&unread, b"").unwrap();
    let beside = locks.join("budgets.0.held");
    fs::write(&beside, format!("{}\n", unread.display())).unwrap();
    let refused = enter(&fixture.host, &locks, B, 5_000).expect_err("an unread directory counts");
    assert!(matches!(refused, BudgetsRefusal::Over { .. }), "{refused}");
    fs::write(&beside, unread.display().to_string()).unwrap();
    let short = enter(&fixture.host, &locks, B, 5_000)
        .expect_err("a file beside an ended owner's entry that reads as no directory counts");
    let counted = format!(
        "{A} (ended, the file budgets.0.held beside its entry reads as no held directory) 5000 bytes"
    );
    assert!(short.to_string().contains(&counted), "{short}");
    fs::write(&beside, format!("{}\n", locks.join("gone").display())).unwrap();
    let _b =
        enter(&fixture.host, &locks, B, 5_000).expect("a directory that is gone holds nothing");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK, "unread"]);
}

/// Another drive's start reads the table. It would take the ended owner's memory for free ever after, had it removed
/// the entry whose line it could not read.
#[test]
fn an_ended_owner_s_entry_whose_line_does_not_read_refuses_the_start_and_keeps_its_charge() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-unread");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = start.directory().unwrap();
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    drop(a);
    let table = format!("the host's table of owner budgets in {}", locks.display());
    let refused = |cause: &str| {
        let unread = enter(&fixture.host, &locks, B, 5_000).expect_err("the charge is not known");
        let line = unread.to_string();
        let named = format!("{table}, entry budgets.0: ");
        assert!(line.starts_with(&named) && line.contains(cause), "{line}");
        assert_eq!(names(&locks), ["budgets.0", "budgets.0.held", TABLE_LOCK]);
    };
    super::owner_budgets::UNREAD_ENTRY.set(Some(libc::EIO));
    refused("os error 5");
    let entry = locks.join("budgets.0");
    let line = fs::read(&entry).unwrap();
    let other = "the ended entry holds another text than one line";
    for (text, cause) in [
        (vec![0xff; 8], "invalid utf-8"),
        (vec![b'7'; 5_000], other),
        (b"many \"3\" a\n".to_vec(), other),
    ] {
        fs::write(&entry, text).unwrap();
        refused(cause);
    }
    fs::write(&entry, line).unwrap();
    let over = enter(&fixture.host, &locks, B, 5_000).expect_err("the entry counts once it reads");
    assert!(matches!(over, BudgetsRefusal::Over { .. }), "{over}");

    dir.clear_released().unwrap();
    fs::write(&entry, [0xff; 8]).unwrap();
    enter(&fixture.host, &locks, B, 5_000).expect("no file stands, so the entry charges nothing");
}

/// The entry charges nothing whatever it holds, so a bad block of the table bars no other start.
#[test]
fn an_ended_owner_s_entry_with_no_file_beside_it_is_removed_with_no_read_of_it() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    drop(enter(&fixture.host, &locks, A, 5_000).expect("the first owner"));
    super::owner_budgets::UNREAD_ENTRY.set(Some(libc::EIO));
    let next = enter(&fixture.host, &locks, B, 8_192);
    let unread = super::owner_budgets::UNREAD_ENTRY.take();
    let _b = next.expect("nothing of the ended owner stands");
    assert_eq!(unread, Some(libc::EIO), "the entry was not read");
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
}

/// Standalone-entry builds recognize `budgets.<n>` when `n` is a canonical decimal `u32`.
fn earlier_number(name: &[u8]) -> Option<u32> {
    super::canonical_number(name.strip_prefix(b"budgets.")?)
}

/// Standalone-entry builds read a locked entry as one line.
fn earlier_read(text: &str) -> Option<((String, u64), Option<u32>)> {
    let (bytes, rest) = text.strip_suffix('\n')?.split_once(' ')?;
    let bytes = super::canonical_number(bytes.as_bytes())?;
    let (processor, name) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let (processor, name) = quoted.split_once("\" ")?;
            (Some(super::canonical_number(processor.as_bytes())?), name)
        }
        None => (None, rest),
    };
    let printable = name.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    (!name.is_empty() && printable).then(|| ((name.to_owned(), bytes), processor))
}

#[test]
fn a_running_owner_s_entry_reads_as_one_line_to_a_build_whose_entries_stand_alone_and_such_an_entry_reads_here()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-pair");
    let a = enter(&fixture.host, &locks, A, 1_000).expect("the first owner");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    start.directory().unwrap();
    assert_eq!(names(&locks), ["budgets.0", "budgets.0.held", TABLE_LOCK]);

    let listed: Vec<(String, u32)> = names(&locks)
        .into_iter()
        .filter_map(|name| Some((earlier_number(name.as_bytes())?, name)))
        .map(|(number, name)| (name, number))
        .collect();
    assert_eq!(
        listed,
        [("budgets.0".to_owned(), 0)],
        "a standalone-entry build lists the entry alone and passes over the file beside it"
    );
    let entry = fs::read_to_string(locks.join("budgets.0")).unwrap();
    assert_eq!(entry, format!("1000 \"3\" {A}\n"), "the entry's bytes");
    assert_eq!(
        earlier_read(&entry),
        Some(((A.to_owned(), 1_000), Some(3))),
        "a standalone-entry build takes a locked entry of another text than one line for malformed"
    );

    let line = format!("2000 \"2\" {B}\n");
    assert!(earlier_read(&line).is_some());
    fs::write(locks.join("budgets.1"), &line).unwrap();
    let other = File::open(locks.join("budgets.1")).unwrap();
    other.lock().unwrap();
    let c = enter(&fixture.host, &locks, C, 3_000).expect(
        "beside a running owner of each build, the second with one line and no file beside it",
    );
    assert_eq!(c.seat().processor(), 1, "processors 3 and 2 are taken");
    let running = OwnerBudgets::counted(&locks).unwrap();
    let stated = |name: &str, bytes: u64, processor: u32| Counted {
        name: name.to_owned(),
        bytes,
        processor: Some(processor),
        ended: false,
    };
    assert_eq!(
        running,
        [
            stated(A, 1_000, 3),
            stated(B, 2_000, 2),
            stated(C, 3_000, 1)
        ]
    );
    let over = enter(&fixture.host, &locks, D, 2_193).expect_err("the three count");
    assert!(matches!(over, BudgetsRefusal::Over { .. }), "{over}");
    assert_eq!(
        names(&locks),
        [
            "budgets.0",
            "budgets.0.held",
            "budgets.1",
            "budgets.2",
            TABLE_LOCK
        ]
    );
    drop((a, c, other));
}

#[test]
fn a_locked_file_beside_a_locked_entry_of_another_text_than_one_held_directory_refuses_the_start() {
    let long = format!("/{}\n", "h".repeat(4 * 4_096));
    let rows: [(&str, &[u8]); 9] = [
        ("an empty file", b""),
        ("no line feed", b"/h"),
        ("a second line", b"/h\n/i\n"),
        ("an empty line", b"\n"),
        ("a relative directory", b"h\n"),
        (
            "a directory spelled otherwise than its escape",
            b"/h\\x41\n",
        ),
        ("a control byte", b"/h\t\n"),
        ("a byte outside UTF-8", b"/h\xff\n"),
        ("a line above the file's bound", long.as_bytes()),
    ];
    for (row, text) in rows {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let _a = enter(&fixture.host, &locks, A, 1).expect("the first owner");
        fs::write(locks.join("budgets.0.held"), text).unwrap();
        let beside = File::open(locks.join("budgets.0.held")).unwrap();
        beside.lock().unwrap();
        let refused = enter(&fixture.host, &locks, B, 1).expect_err(row);
        let said = refused.to_string();
        assert_eq!(kind(refused), ("table", ErrorKind::InvalidData), "{row}");
        assert!(
            said.contains("entry budgets.0: ") && said.contains("budgets.0.held"),
            "{row}: {said}"
        );
        assert_eq!(
            names(&locks),
            ["budgets.0", "budgets.0.held", TABLE_LOCK],
            "{row}"
        );
    }
}

#[test]
fn an_ended_owner_s_file_is_removed_beside_a_later_owner_s_locked_entry_and_where_its_entry_is_gone()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the first owner");
    // Both files are unlocked, as an ended owner leaves them.
    fs::write(locks.join("budgets.0.held"), "/h").unwrap();
    fs::write(locks.join("budgets.7.held"), "/i\n").unwrap();
    let b =
        enter(&fixture.host, &locks, B, 3_000).expect("the file beside the entry is no owner's");
    assert_eq!(names(&locks), ["budgets.0", "budgets.1", TABLE_LOCK]);
    let over = enter(&fixture.host, &locks, C, 193).expect_err("the two running owners count");
    assert!(matches!(over, BudgetsRefusal::Over { .. }), "{over}");
    drop((a, b));
}

/// Rejects a table that judges an ended entry by its owner's whole directory, where one end that left files
/// makes every later end of that owner count, and a start that takes the number of a removed directory
/// while an entry of the table still names it.
#[test]
fn an_ended_entry_counts_for_its_own_start_s_files_and_a_later_start_takes_no_directory_an_entry_names()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-start");
    let started = || {
        let start = scratch.lock.held_start(scratch.pool()).unwrap();
        let dir = start.directory().unwrap().clone();
        dir.mapped("arena", 4096, |_| Ok(())).unwrap();
        dir
    };
    let killed = enter(&fixture.host, &locks, A, 1_000).expect("the start that is killed");
    let left = started();
    drop(killed);
    for restart in 0..8 {
        let entry = enter(&fixture.host, &locks, A, 1_000);
        let entry = entry.unwrap_or_else(|refused| panic!("restart {restart}: {refused}"));
        started().clear_released().unwrap();
        drop(entry);
    }
    let held = ["budgets.0", "budgets.0.held", "budgets.1", "budgets.1.held"];
    let predecessor = enter(&fixture.host, &locks, A, 1_000).expect("the predecessor");
    let first = started();
    let successor = enter(&fixture.host, &locks, A, 1_000).expect("the successor enters beside it");
    assert_eq!(
        names(&locks),
        [&held[..], &["budgets.2", TABLE_LOCK]].concat()
    );
    first.clear_released().unwrap();
    drop(predecessor);
    let second = started();
    assert_ne!(
        second.path(),
        first.path(),
        "the entry that ended still names it"
    );
    let _b =
        enter(&fixture.host, &locks, B, 6_192).expect("the killed start and the successor count");
    assert_eq!(
        names(&locks),
        [
            "budgets.0",
            "budgets.0.held",
            "budgets.1",
            "budgets.2",
            "budgets.2.held",
            TABLE_LOCK
        ]
    );
    drop((successor, left));
}

/// Rejects a file beside an entry that is held to an entry's bound of 4,096 bytes: the escaped line of a
/// directory the native library takes is up to four times as long as the directory's path.
#[test]
fn the_file_beside_an_entry_holds_the_longest_directory_the_native_library_takes_with_every_byte_escaped()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-long");
    let owner = scratch.held.path().parent().unwrap().file_name().unwrap();
    let mut pool = scratch.pool().to_owned();
    let room = super::held_memory::LIBRARY_PATH - pool.as_os_str().len() - owner.len() - 3;
    let mut lengths = vec![255; room / 256];
    match room % 256 {
        0 => {}
        1 => lengths.splice(..1, [254, 1]).for_each(drop),
        rest => lengths.push(rest - 1),
    }
    for length in lengths {
        pool.push(OsStr::from_bytes(&vec![0xff; length]));
    }
    owner_dir(&pool).unwrap();
    let a = enter(&fixture.host, &locks, A, 1_000).expect("the first owner");
    let start = scratch.lock.held_start(&pool).unwrap();
    let dir = start.directory().expect("the longest directory");
    assert_eq!(
        dir.path().as_os_str().len(),
        super::held_memory::LIBRARY_PATH
    );
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    let line = fs::read(locks.join("budgets.0.held")).unwrap().len();
    assert!(line > 3 * 4096, "the line is {line} bytes long");
    let b = enter(&fixture.host, &locks, B, 1_000).expect("the locked file reads as one directory");
    drop(a);
    let over = enter(&fixture.host, &locks, C, 7_000).expect_err("the ended owner's bytes count");
    let said = over.to_string();
    assert!(
        said.contains(&format!("{A} (ended, its files stand under ")),
        "{said}"
    );
    drop(b);
}

/// Rejects a scan that unlinks the file beside an entry whose owner ended between the scan's try of the
/// entry's lock and its try of the file's lock: the next scan then drops the entry while its files stand.
#[test]
fn an_owner_that_ends_between_a_scan_s_two_tries_keeps_the_file_beside_its_entry_and_counts_as_ended()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-ends");
    let a = enter(&fixture.host, &locks, A, 5_000).expect("the owner");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = start.directory().unwrap();
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    let act = replay_control::ahead_of("heldBeside", move || drop(a));
    let counted = format!(
        "{A} (ended, its files stand under {}) 5000 bytes",
        dir.path().display()
    );
    for scan in ["the scan the owner ended in", "the next scan"] {
        let refused = enter(&fixture.host, &locks, B, 5_000).expect_err(scan);
        assert!(refused.to_string().contains(&counted), "{scan}: {refused}");
        assert_eq!(
            names(&locks),
            ["budgets.0", "budgets.0.held", TABLE_LOCK],
            "{scan}"
        );
    }
    drop(act);
}

/// Rejects a table that counts a killed owner against its own next start. On a host short by one budget that
/// start would end at the table with the sum's line, ahead of the boot's mark, whose line names the reboot.
#[test]
fn an_ended_owner_s_entry_counts_against_another_owner_s_start_and_not_against_its_own_next_one() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-own");
    let gone = enter(&fixture.host, &locks, C, 1).expect("an owner that ends clean");
    let killed = enter(&fixture.host, &locks, A, 5_000).expect("the owner that is killed");
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = start.directory().unwrap();
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    drop((gone, killed));
    let counted = format!(
        "{A} (ended, its files stand under {}) 5000 bytes",
        dir.path().display()
    );
    let other = enter(&fixture.host, &locks, B, 5_000).expect_err("another owner's start");
    assert!(other.to_string().contains(&counted), "{other}");
    pages(&fixture.host, 0, "1000");
    let ten: Vec<u32> = (0..10).collect();
    let process = |bytes| OwnerBudgets::admits(&fixture.host, &locks, 2, bytes, &process(&ten));
    process(1_596).expect("5,000 and 2 times 1,596 are 8,192");
    let several = process(1_597).expect_err("the start of a process of two other owners");
    assert!(several.to_string().contains(&counted), "{several}");
    let next = enter(&fixture.host, &locks, A, 5_000).expect("the killed owner's own next start");
    assert_eq!(
        names(&locks),
        ["budgets.0", "budgets.1", "budgets.1.held", TABLE_LOCK]
    );
    let beside = enter(&fixture.host, &locks, B, 1).expect_err("both count against another owner");
    assert!(beside.to_string().contains(&counted), "{beside}");
    drop(next);
}

/// Rejects a spread that weighs a node by an ended owner's entry. One owner runs on node 0, the controller's
/// node, and the one that ran on node 1 was killed with its files standing. No running owner holds a byte on
/// node 1, so the killed owner's next start and a third owner's start both belong there.
#[test]
fn a_killed_owner_s_entry_weighs_on_no_node_at_its_own_next_start_or_at_another_owner_s() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1, 2]), (1, &[3, 4, 5])]);
    controller(host, Some("0\n"));
    let scratch = super::ScratchStart::new("budgets-node");
    let start = |owner: &str| {
        let permitted = [0, 1, 2, 3, 4, 5];
        let entry = seated(host, &locks, owner, &permitted, Some(CONTROLLER));
        entry.expect("two free processors or more")
    };
    let running = start(B);
    let killed = start(A);
    assert_eq!(
        [running.seat().node(), killed.seat().node()],
        [Some(0), Some(1)],
        "one owner a node"
    );
    let held = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = held.directory().unwrap();
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    drop(killed);
    let own = start(A).seat().node();
    let other = start(C).seat().node();
    assert_eq!(
        [own, other],
        [Some(1), Some(1)],
        "the killed owner's own next start, and a third owner's"
    );
}

/// Rejects a spread in which an ended owner's entry makes a tie or breaks one, and one that leaves its processor
/// out and counts its bytes for the running owner behind it. Each running owner's budget is one byte, and the
/// ended one's is one byte or eight. The one ended entry names a processor of node 1. Beside one running owner on
/// node 0 the next start takes node 1, which is not its controller's. Beside one running owner on each node a
/// start takes the node its controller states, node 1 as well as node 0.
#[test]
fn beside_an_ended_entry_a_start_takes_its_controller_s_node_only_at_a_tie_of_the_running_owners() {
    for (ended, place) in [(1, "budgets-tie"), (8, "budgets-tie-of-eight")] {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let host = &fixture.host;
        topology(host, &[(0, &[0, 1, 2]), (1, &[3, 4, 5])]);
        let scratch = super::ScratchStart::new(place);
        let start = |owner: &str, stated: &str, bytes: u64| {
            controller(host, Some(stated));
            let seating = Seating {
                permitted: &[0, 1, 2, 3, 4, 5],
                standing: AWAY,
                controller: Some(CONTROLLER),
                arena: ARENA,
                checks: 0,
                bind: &unbound,
            };
            let entry = OwnerBudgets::enter(host, &locks, Path::new(owner), bytes, &seating);
            entry.expect("two free processors or more")
        };
        let first = start(A, "0\n", 1);
        let killed = start(B, "0\n", ended);
        assert_eq!(
            [first.seat().node(), killed.seat().node()],
            [Some(0), Some(1)],
            "one owner a node, {ended} bytes ended"
        );
        let held = scratch.lock.held_start(scratch.pool()).unwrap();
        let dir = held.directory().unwrap();
        dir.mapped("arena", 4096, |_| Ok(())).unwrap();
        drop(killed);
        let second = start(C, "0\n", 1);
        assert_eq!(
            second.seat().node(),
            Some(1),
            "the running owners hold one byte on node 0 and none on node 1, {ended} bytes ended"
        );
        let at_a_tie = ["1\n", "0\n"].map(|stated| start(D, stated, 1).seat().node());
        assert_eq!(
            at_a_tie,
            [Some(1), Some(0)],
            "the running owners hold one byte on each node, {ended} bytes ended"
        );
    }
}

/// The seat of a start whose thread stands on processor 1 and can take no other, with processor 3 for its recovery: its
/// processor, its recovery processors and its lines, or its refusal.
fn held_to_one(host: &Host, locks: &Path) -> Result<(u32, Vec<u32>, Vec<String>), String> {
    let bind = |processor: u32| match processor == 1 {
        true => Ok(None),
        false => Err(io::Error::other("a running owner holds processor 1")),
    };
    let seating = Seating {
        permitted: &[1, 3],
        standing: 1,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &bind,
    };
    let entered = OwnerBudgets::enter_standing(host, locks, Path::new(C), 1, &seating);
    let entry = entered.map_err(|refused| refused.to_string())?;
    let seat = entry.seat();
    let (recovery, said) = (seat.recovery().to_vec(), seat.said().to_vec());
    Ok((seat.processor(), recovery, said))
}

/// Rejects a start that is led by the nodes' bytes from the one processor it can take, which is free, and is then
/// refused as if a running owner held it. A running owner of one byte polls on processor 2 of node 0, where
/// processor 1 stands, and the start's recovery processor stands on node 1. No running owner holds a byte on
/// node 1, and an ended one's entry of two bytes stands there or none does.
#[test]
fn a_start_that_can_take_one_processor_alone_takes_it_where_it_is_free_whatever_its_node_holds() {
    for ended in [true, false] {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let host = &fixture.host;
        topology(host, &[(0, &[0, 1, 2]), (1, &[3])]);
        let killed = enter(host, &locks, B, 2).expect("the owner that ends");
        assert_eq!(killed.seat().node(), Some(1), "premise: node 1");
        drop(killed);
        if ended {
            fs::write(locks.join("budgets.0.held"), b"/pool/\xff/0\n").unwrap();
        }
        let running = asking(host, &locks, A, (&[0, 2], AWAY), 0).expect("the running owner");
        assert_eq!(running.seat().processor(), 2);
        let counted = OwnerBudgets::counted(&locks).unwrap();
        let counted: Vec<_> = (counted.iter())
            .map(|entry| (entry.bytes, entry.processor, entry.ended))
            .collect();
        let rows = [(2, Some(3), true), (1, Some(2), false)];
        assert_eq!(counted, rows[usize::from(!ended)..]);
        assert_eq!(
            held_to_one(host, &locks),
            Ok((1, vec![3], vec![seat_line("processor 1 of node 0", &[3])])),
            "beside an ended owner's entry on node 1: {ended}"
        );
    }
}

/// Rejects a start that takes the one processor it can take from a running owner. That owner polls on processor 1 in
/// the first turn. In the second it polls on processor 2 and its check file names processor 1.
#[test]
fn a_start_that_can_take_one_processor_alone_is_refused_where_a_running_owner_polls_or_checks_on_it()
 {
    for (permitted, checks, holds) in [(&[0, 1][..], 0, (1, vec![])), (&[0, 1, 2], 1, (2, vec![1]))]
    {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let host = &fixture.host;
        topology(host, &[(0, &[0, 1, 2]), (1, &[3])]);
        let running = asking(host, &locks, A, (permitted, AWAY), checks).expect("free processors");
        let (processor, checking, _) = seats(&running);
        assert_eq!((processor, checking), holds);
        let before = names(&locks);
        assert_eq!(
            held_to_one(host, &locks),
            Err("the bind to processor 3: a running owner holds processor 1".to_owned())
        );
        assert_eq!(names(&locks), before, "a refused start leaves no entry");
    }
}

/// Rejects a spread that leaves the ended entries out of the bytes and not out of the processors: the running
/// owner's byte then counts for the node of the entry ahead of its own. An ended owner's entry on node 1 stands first
/// and a running owner's on node 0 behind it, so the next start belongs on node 1, which is not its controller's.
#[test]
fn a_running_owner_s_bytes_count_for_its_own_node_behind_an_ended_entry_of_the_other_node() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(host, &[(0, &[0, 1]), (1, &[2, 3])]);
    controller(host, Some("0\n"));
    drop(seated(host, &locks, A, &[2, 3], Some(CONTROLLER)).expect("the owner that ends"));
    fs::write(locks.join("budgets.0.held"), b"/pool/\xff/0\n").unwrap();
    let _running = seated(host, &locks, B, &[0, 1], Some(CONTROLLER)).expect("two processors");
    let counted = OwnerBudgets::counted(&locks).unwrap();
    let counted: Vec<_> = (counted.iter())
        .map(|entry| (entry.processor, entry.ended))
        .collect();
    assert_eq!(counted, [(Some(3), true), (Some(1), false)]);
    let next = seated(host, &locks, C, &[0, 1, 2, 3], Some(CONTROLLER));
    assert_eq!(
        next.expect("three free processors").seat().node(),
        Some(1),
        "the running owner holds one byte on node 0, and no running owner holds one on node 1"
    );
}

/// Rejects a start that calls an ended owner a running one because its entry names no processor, and one that says
/// nothing of a running owner whose entry names none. The ended owner's entry stands first.
#[test]
fn a_start_says_of_running_owners_alone_that_their_entries_name_no_processor() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    drop(enter(host, &locks, A, 1).expect("the start that makes the directory"));
    fs::write(locks.join("budgets.0"), format!("1 {A}\n")).unwrap();
    fs::write(locks.join("budgets.0.held"), b"/pool/\xff/0\n").unwrap();
    let running = enter(host, &locks, B, 1).expect("the running owner");
    fs::write(locks.join("budgets.1"), format!("1 {B}\n")).unwrap();
    let counted = OwnerBudgets::counted(&locks).unwrap();
    let counted: Vec<_> = (counted.iter())
        .map(|entry| (entry.processor, entry.ended))
        .collect();
    assert_eq!(counted, [(None, true), (None, false)]);
    let next = seated(host, &locks, C, &[0, 1, 2], None).expect("three free processors");
    assert_eq!(
        next.seat().said()[1..],
        [format!(
            "the running owner {B} holds a processor its entry does not name: this start knows the named \
             processors alone and can take that one"
        )]
    );
    drop(running);
}

/// Rejects a start that fails on a file beside another owner's entry whose bytes are no UTF-8: the scan
/// counts that entry as one that names no held directory, so the file names no start's number either.
#[test]
fn a_file_beside_an_ended_owner_s_entry_that_is_no_utf_8_names_no_number_and_refuses_no_start() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-bytes");
    drop(enter(&fixture.host, &locks, B, 1_000).expect("the owner that ends"));
    fs::write(locks.join("budgets.0.held"), b"/pool/\xff/0\n").unwrap();
    let _a = enter(&fixture.host, &locks, A, 1_000).expect("the ended owner's bytes fit");
    assert_eq!(
        names(&locks),
        ["budgets.0", "budgets.0.held", "budgets.1", TABLE_LOCK],
        "the ended owner's entry stands and counts"
    );
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let made = start
        .directory()
        .expect("another owner's file names no number of this start's");
    assert_eq!(
        fs::read_to_string(locks.join("budgets.1.held")).unwrap(),
        format!("{}\n", made.path().display()),
        "the start makes its directory and names it"
    );
}

/// Rejects a scan that reads the line of a build that named the owner's directory as a start's directory:
/// that build's empty start directory then counts as a file, and its owner's bytes stay taken with no page
/// held.
#[test]
fn a_line_that_names_an_owner_s_directory_counts_while_a_start_directory_below_it_holds_an_entry() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let scratch = super::ScratchStart::new("budgets-owner-line");
    let owner = scratch.held.path().parent().unwrap().to_owned();
    let ended = || {
        drop(enter(&fixture.host, &locks, B, 5_000).expect("the owner that ends"));
        fs::write(
            locks.join("budgets.0.held"),
            format!("{}\n", owner.display()),
        )
        .unwrap();
    };
    ended();
    drop(enter(&fixture.host, &locks, A, 5_000).expect("an empty start directory holds no page"));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    scratch.held.mapped("arena", 4096, |_| Ok(())).unwrap();
    ended();
    let refused = enter(&fixture.host, &locks, A, 5_000).expect_err("the file below counts");
    let counted = format!(
        "{B} (ended, its files stand under {}) 5000 bytes",
        owner.display()
    );
    assert!(refused.to_string().contains(&counted), "{refused}");
}

fn process<'a>(permitted: &'a [u32]) -> Seating<'a> {
    Seating {
        permitted,
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 3,
        bind: &unbound,
    }
}

fn unseated_process(owner: u8, owners: u8, permitted: usize, free: usize, held: &str) -> String {
    let limit = spdk_sys::RTE_MAX_LCORE;
    format!(
        "owner {owner} of this start's {owners} owners takes 5 processors of its share, for its thread, its \
         recovery helpers and its 3 checking threads; the host's running owners leave {free} of the share's \
         {permitted} permitted processors free, {free} of them below {limit}, the native environment's limit \
         on a core's number, below which the owner's thread takes its own;{held} this owner has not \
         started"
    )
}

#[test]
fn a_process_of_three_owners_is_refused_ahead_of_its_first_entry_below_five_free_processors_a_share()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "12");
    let two = process(&[0, 1]);
    let whole = OwnerBudgets::admits(host, &locks, 3, 1, &two).expect_err(
        "a judgment that holds each owner to its own entry admits the process, and its third owner is \
         refused behind two starts",
    );
    assert_eq!(whole.to_string(), unseated_process(0, 3, 1, 1, ""));
    assert!(matches!(
        whole,
        BudgetsRefusal::Owners {
            owners: 3,
            short: Short::Processors {
                owner: 0,
                free: 1,
                ..
            }
        }
    ));
    assert_eq!(names(&locks), [TABLE_LOCK], "the judgment makes no entry");
    OwnerBudgets::admits(host, &locks, 1, 1, &two)
        .expect("one owner on two processors runs no checking thread, as its own start does");
    let fifteen: Vec<u32> = (0..15).collect();
    let fourteen = OwnerBudgets::admits(host, &locks, 3, 1, &process(&fifteen[..14]));
    let fourteen = fourteen.expect_err("the third share holds four");
    assert_eq!(fourteen.to_string(), unseated_process(2, 3, 4, 4, ""));
    let whole = process(&fifteen);
    OwnerBudgets::admits(host, &locks, 3, 1, &whole).expect("three shares of five");
    let _a = seated(host, &locks, A, &fifteen, None).expect("a running owner");
    let beside =
        OwnerBudgets::admits(host, &locks, 3, 1, &whole).expect_err("fourteen are left free");
    let held = format!(" {A} holds processor 14,");
    assert_eq!(beside.to_string(), unseated_process(2, 3, 5, 4, &held));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
    let entered = [B, C].map(|owner| seated(host, &locks, owner, &[0, 1], None));
    let [second, third] = entered.map(|entered| entered.map(drop).map_err(kind));
    assert_eq!(
        (second, third),
        (Ok(()), Ok(())),
        "each owner's own entry admits two on two processors"
    );
}

/// The processors that three owners' threads and checking threads take as each enters the table under the
/// permitted set `of` gives it.
fn polled(of: impl Fn(u8) -> Vec<u32>) -> Vec<u32> {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "9");
    let mut entries = Vec::new();
    for (index, owner) in (0..).zip([A, B, C]) {
        let own = of(index);
        let entry = asking(host, &locks, owner, (&own, AWAY), 3);
        entries.push(entry.expect("the owner enters"));
    }
    let taken = entries.iter().flat_map(|entry| {
        let checks = entry.seat().checks().iter().copied();
        checks.chain([entry.seat().processor()])
    });
    taken.collect()
}

#[test]
fn three_owners_poll_and_check_on_twelve_processors_of_fifteen_under_one_set_and_under_shares() {
    let fifteen: Vec<u32> = (0..15).collect();
    let apart = |taken: Vec<u32>| taken.into_iter().collect::<BTreeSet<u32>>().len();
    assert_eq!(apart(polled(|_| fifteen.clone())), 12);
    assert_eq!(apart(polled(|index| share(&fifteen, 3, index))), 12);
}

/// Owner 0 of three has the share 0, 3, 6, 9 and 12. The running owner polls on 14 and checks on 11, 12 and 13, so the
/// share holds four processors for the owner's five threads.
#[test]
fn a_process_of_several_owners_leaves_out_the_processors_that_a_running_owner_s_check_file_names() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "12");
    let fifteen: Vec<u32> = (0..15).collect();
    let a = asking(host, &locks, A, (&fifteen, AWAY), 3).expect("a running owner");
    assert_eq!(seats(&a), (14, vec![11, 12, 13], (0..11).collect()));
    let judged = || OwnerBudgets::admits(host, &locks, 3, 1, &process(&fifteen));
    let refused = judged().expect_err("a judgment by the entries alone counts five for owner 0");
    let held =
        format!(" {A} holds processor 14, the body checks of running owners hold processors [12],");
    assert_eq!(refused.to_string(), unseated_process(0, 3, 5, 4, &held));
    drop(a);
    judged().expect("an ended owner's check file holds no processor");
}

/// Owner 0 of two has processor 2 and five that lie at the native environment's limit or above it. The running owner
/// polls on 4 and checks on 2.
#[test]
fn a_process_of_several_owners_is_refused_where_its_one_core_is_a_running_owner_s_check_processor()
{
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "11");
    let a = asking(host, &locks, A, (&[0, 2, 4], AWAY), 1).expect("a running owner");
    assert_eq!(seats(&a), (4, vec![2], vec![0]));
    let limit = spdk_sys::RTE_MAX_LCORE;
    let permitted: Vec<u32> = [2, 3].into_iter().chain(limit..limit + 10).collect();
    let judged = || OwnerBudgets::admits(host, &locks, 2, 1, &process(&permitted));
    let refused = judged().expect_err("a count of five clear processors holds no core");
    assert!(
        matches!(
            refused,
            BudgetsRefusal::Owners {
                owners: 2,
                short: Short::Processors {
                    owner: 0,
                    permitted: 6,
                    free: 5,
                    cores: 0,
                    ref checks,
                    ..
                }
            } if *checks == [2]
        ),
        "{refused}"
    );
    drop(a);
    judged().expect("processor 2 is clear once its owner ended");
}

/// Owner 0 of two has the processors 0, 2, 4, 6, 8 and 10. An ended owner whose files stand polled on 2, and a running
/// owner checks on 10.
#[test]
fn a_process_of_several_owners_takes_the_processor_of_an_ended_owner_whose_files_stand() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "11");
    drop(asking(host, &locks, B, (&[1, 2], AWAY), 0).expect("the owner that ends"));
    fs::write(locks.join("budgets.0.held"), b"/pool/\xff/0\n").unwrap();
    let a = asking(host, &locks, A, (&[9, 10, 13], AWAY), 1).expect("a running owner");
    assert_eq!(seats(&a), (13, vec![10], vec![9]));
    let counted = OwnerBudgets::counted(&locks).unwrap();
    let counted: Vec<_> = (counted.iter())
        .map(|entry| (entry.processor, entry.ended))
        .collect();
    assert_eq!(counted, [(Some(2), true), (Some(13), false)]);
    let twelve: Vec<u32> = (0..12).collect();
    OwnerBudgets::admits(host, &locks, 2, 1, &process(&twelve))
        .expect("0, 2, 4, 6 and 8 are clear");
}

/// Rejects an admission that weighs a node by an ended owner's entry, and one that weighs a node by no entry. The
/// free pages of node 1 hold one arena, and those of node 0 hold both. Owner 0 of the process has processors of
/// both nodes, and owner 1 has processors of node 1 alone. B runs on node 1 with one byte. A runs on node 0 with
/// two and is then killed with its files standing. Beside both, node 1 is the lighter node: owner 0's arena goes
/// there, and owner 1's finds no room. Behind A's end no running owner holds a byte on node 0, so owner 0's arena
/// goes there and owner 1's fits on node 1. The last turn states node 1 for the controller, which decides at a tie
/// alone, and so rejects an admission that weighs the ended entry with as many bytes as B's.
#[test]
fn a_process_of_several_owners_weighs_no_node_by_an_ended_owner_s_entry_whose_files_stand() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    topology(
        host,
        &[(0, &[0, 1, 6, 8, 10, 12]), (1, &[2, 3, 4, 5, 7, 9, 11, 13])],
    );
    let scratch = super::ScratchStart::new("budgets-admits");
    let _running = enter(host, &locks, B, 1).expect("the owner that runs on");
    let killed = enter(host, &locks, A, 2).expect("the owner that is killed");
    let held = scratch.lock.held_start(scratch.pool()).unwrap();
    let dir = held.directory().unwrap();
    dir.mapped("arena", 4096, |_| Ok(())).unwrap();
    pages(host, 0, "100");
    pages(host, 1, "5");
    let ten: Vec<u32> = (4..14).collect();
    let judged = || {
        let admitted = OwnerBudgets::admits(host, &locks, 2, 1, &process(&ten));
        admitted.map_err(|refused| refused.to_string())
    };
    assert_eq!(
        judged(),
        Err(
            "the arenas of this start's 2 owners ask 6 free 2 MiB hugepages of node 1, which reports 5: each \
             owner's arena stands whole on one node, and no node with a free processor holds the pages of one \
             arena more"
                .to_owned()
        ),
        "two running owners: two bytes on node 0 and one on node 1"
    );
    drop(killed);
    let counted = OwnerBudgets::counted(&locks).unwrap();
    let counted: Vec<_> = (counted.iter())
        .map(|entry| (entry.bytes, entry.processor, entry.ended))
        .collect();
    assert_eq!(counted, [(1, Some(3), false), (2, Some(1), true)]);
    assert_eq!(
        judged(),
        Ok(()),
        "one running owner: no byte on node 0 and one on node 1"
    );
    controller(host, Some("1\n"));
    let near = Seating {
        controller: Some(CONTROLLER),
        ..process(&ten)
    };
    let near = OwnerBudgets::admits(host, &locks, 2, 1, &near);
    assert_eq!(
        near.map_err(|refused| refused.to_string()),
        Ok(()),
        "no tie: a byte of the ended owner on node 0 makes one, and the controller's node 1 wins it"
    );
}

#[test]
fn the_shares_of_a_permitted_set_part_it_whole_and_each_holds_a_core_the_environment_takes() {
    let host: Vec<u32> = (0..192).collect();
    for owners in 1..=8 {
        let shares: Vec<Vec<u32>> = (0..owners)
            .map(|index| share(&host, owners, index))
            .collect();
        let mut all: Vec<u32> = shares.concat();
        all.sort_unstable();
        assert_eq!(all, host, "{owners} shares part the set");
        let least = shares.iter().map(Vec::len).min();
        assert_eq!(
            least,
            Some(192 / usize::from(owners)),
            "{owners} even shares"
        );
        for own in &shares {
            let cores = own.iter().filter(|core| **core < 128).count();
            assert!(cores >= 16, "{owners} owners: {own:?}");
        }
    }
    assert_eq!(share(&[9, 3, 3, 7], 2, 0), [3, 9]);
    assert_eq!(share(&[9, 3, 3, 7], 2, 1), [7]);
    assert!(share(&host, 2, 2).is_empty(), "no third share of two");
    assert!(share(&host, 0, 0).is_empty());
}

#[test]
fn a_process_is_judged_on_the_bytes_of_all_its_owners_beside_the_running_ones() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    pages(host, 0, "12");
    let _a = enter(host, &locks, A, 2_000).expect("a running owner");
    let twenty: Vec<u32> = (0..20).collect();
    let every = process(&twenty);
    OwnerBudgets::admits(host, &locks, 3, 2_064, &every)
        .expect("2,000 and 3 times 2,064 are 8,192");
    let over = OwnerBudgets::admits(host, &locks, 3, 2_065, &every).expect_err("three bytes above");
    assert_eq!(
        over.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 8195 bytes the budgets of its owners \
             admit: {A} 2000 bytes, this start's 3 owners 2065 bytes each"
        ),
        "a judgment of one owner's bytes admits 2,000 and 2,065"
    );
    assert!(matches!(
        over,
        BudgetsRefusal::Owners {
            owners: 3,
            short: Short::Memory {
                host: 8_192,
                bytes: 2_065,
                ..
            }
        }
    ));
    assert_eq!(names(&locks), ["budgets.0", TABLE_LOCK]);
}

#[test]
fn a_process_divides_over_two_nodes_with_each_owner_s_arena_whole_on_one_and_is_refused_with_the_node()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let twenty: Vec<u32> = (0..20).collect();
    topology(host, &[(0, &twenty[..10]), (1, &twenty[10..])]);
    pages(host, 0, "9");
    pages(host, 1, "3");
    let every = process(&twenty);
    OwnerBudgets::admits(host, &locks, 3, 1, &every)
        .expect("one arena on node 1 and two on node 0");
    let four = OwnerBudgets::admits(host, &locks, 4, 1, &every).expect_err("a fourth arena");
    assert_eq!(
        four.to_string(),
        "the arenas of this start's 4 owners ask 6 free 2 MiB hugepages of node 1, which reports 3: each \
         owner's arena stands whole on one node, and no node with a free processor holds the pages of one \
         arena more",
        "a judgment of the pages of all nodes together admits four arenas of three pages on nine"
    );
    let mut nodes = Vec::new();
    let mut entries = Vec::new();
    for (index, (owner, left)) in (0..).zip([(A, (1, "0")), (B, (0, "3")), (C, (0, "0"))]) {
        let own = share(&twenty, 3, index);
        let entry = seated(host, &locks, owner, &own, None).unwrap();
        nodes.push(entry.seat().node());
        pages(host, left.0, left.1);
        entries.push(entry);
    }
    assert_eq!(
        nodes,
        [Some(1), Some(0), Some(0)],
        "the owners' entries stand where the judgment counted their arenas"
    );
    pages(host, 0, "6");
    fs::remove_file(
        host.sys
            .join("devices/system/node/node1/hugepages/hugepages-2048kB/free_hugepages"),
    )
    .unwrap();
    drop(entries);
    let unread =
        OwnerBudgets::admits(host, &locks, 2, 1, &every).expect_err("a count that is gone");
    assert_eq!(
        unread.to_string(),
        "the arenas of this start's 2 owners ask 3 free 2 MiB hugepages of node 1, whose count of free 2 MiB \
         hugepages does not read"
    );
}

#[test]
fn a_process_is_judged_on_the_pages_of_its_arenas_its_drive_s_holder_and_the_environment_s_heap_together()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let twenty: Vec<u32> = (0..20).collect();
    topology(host, &[(0, &twenty)]);
    let every = process(&twenty);
    let one = "";
    let holder = "1 for the thread that holds the drive, ";
    for (owners, arenas, holder, heap, heap_pages, asked) in [
        (1, 3, one, 2_596_224, 2, 5),
        (2, 6, holder, 3_218_240, 2, 9),
        (4, 12, holder, 4_462_272, 3, 16),
    ] {
        pages(host, 0, &asked.to_string());
        OwnerBudgets::admits(host, &locks, owners, 1, &every).expect("every page asked is free");
        pages(host, 0, &(asked - 1).to_string());
        let short = OwnerBudgets::admits(host, &locks, owners, 1, &every)
            .expect_err("the arenas fit, and one page is missing beside them");
        assert_eq!(
            short.to_string(),
            format!(
                "this start's {owners} owners ask {asked} free 2 MiB hugepages of the host, {arenas} for their \
                 arenas, {holder}and {heap_pages} for the {heap} bytes of the native environment's heap, \
                 1974208 for its probe and 622016 for each owner's port, and the host's nodes report {}",
                asked - 1
            )
        );
    }
    // With VFIO in its no-IOMMU mode and no IOMMU unit a start keeps its memory in named files, and its list takes
    // one page beside the five of one owner above.
    let mode = host
        .sys
        .join("module/vfio/parameters/enable_unsafe_noiommu_mode");
    fs::write(&mode, "Y\n").unwrap();
    pages(host, 0, "6");
    OwnerBudgets::admits(host, &locks, 1, 1, &every).expect("every page asked is free");
    pages(host, 0, "5");
    let short = OwnerBudgets::admits(host, &locks, 1, 1, &every)
        .expect_err("the page of the start's list is missing");
    assert_eq!(
        short.to_string(),
        "this start's 1 owners ask 6 free 2 MiB hugepages of the host, 3 for their arenas, and 2 for the 2596224 \
         bytes of the native environment's heap, 1974208 for its probe and 622016 for each owner's port, 1 for \
         the list of a start that keeps its memory in named files, and the host's nodes report 5"
    );
}

#[test]
fn the_page_of_the_thread_that_holds_the_drive_is_asked_of_node_0_beside_the_arenas_there() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let twenty: Vec<u32> = (0..20).collect();
    topology(host, &[(0, &twenty)]);
    let every = process(&twenty);
    pages(host, 1, "100");
    pages(host, 0, "7");
    OwnerBudgets::admits(host, &locks, 2, 1, &every)
        .expect("two arenas of three pages and the holder's page");
    pages(host, 0, "6");
    let short = OwnerBudgets::admits(host, &locks, 2, 1, &every)
        .expect_err("the holder's page leaves the second arena five less three");
    assert_eq!(
        short.to_string(),
        "the arenas of this start's 2 owners and the page of the thread that holds the drive ask 7 free 2 MiB \
         hugepages of node 0, which reports 6: each owner's arena stands whole on one node, and no node \
         with a free processor holds the pages of one arena more"
    );
}

/// Every permitted processor stands on node 1, which holds each arena and the heap.
#[test]
fn the_page_of_the_thread_that_holds_the_drive_is_asked_of_node_0_where_no_owner_sits_there() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let ten: Vec<u32> = (0..10).collect();
    topology(host, &[(1, &ten)]);
    let every = process(&ten);
    pages(host, 1, "100");
    pages(host, 0, "0");
    let short = OwnerBudgets::admits(host, &locks, 2, 1, &every)
        .expect_err("the host's sum covers the holder's page, and node 0 has none");
    assert_eq!(
        short.to_string(),
        "the page of the thread that holds the drive asks 1 free 2 MiB hugepage of node 0, which reports 0: \
         that page stands on this node wherever the owners' arenas stand"
    );
    OwnerBudgets::admits(host, &locks, 1, 1, &every).expect("one owner maps no page for a holder");
    pages(host, 0, "1");
    OwnerBudgets::admits(host, &locks, 2, 1, &every).expect("node 0 holds the page");
}

#[test]
fn an_entry_grows_by_the_bytes_its_owner_keeps_mapped_and_a_later_start_counts_them() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let line = |name: &str| fs::read_to_string(locks.join(name)).unwrap();
    let mut a = enter(host, &locks, A, 999).expect("the owner that keeps bytes");
    let _b = enter(host, &locks, B, 2_000).expect("its sibling");
    a.grow(host, &locks, 1).expect("one byte kept");
    assert_eq!(line("budgets.0"), format!("1000 \"3\" {A}\n"));
    let start = enter(host, &locks, C, 5_193).expect_err("1,000, 2,000 and 5,193 are 8,193");
    assert_eq!(
        start.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 8193 bytes the budgets of its owners \
             admit: {A} 1000 bytes, {B} 2000 bytes, this start's {C} 5193 bytes"
        ),
        "an entry that keeps its first line admits the start"
    );
    let kept = a
        .grow(host, &locks, 5_193)
        .expect_err("the same sum by a second growth");
    assert_eq!(
        kept.to_string(),
        format!(
            "the host reports 8192 bytes of memory, fewer than the 8193 bytes of its owners' budgets and of \
             the 5193 bytes that {A} keeps mapped behind its end: {A} 1000 bytes, {B} 2000 bytes"
        )
    );
    assert_eq!(kind(kept), ("kept", ErrorKind::Other));
    assert_eq!(line("budgets.0"), format!("1000 \"3\" {A}\n"));
    a.grow(host, &locks, 5_192)
        .expect("a sum at the host's memory");
    assert_eq!(line("budgets.0"), format!("6192 \"3\" {A}\n"));
    let counted = OwnerBudgets::counted(&locks).unwrap();
    let bytes: Vec<u64> = counted.iter().map(|owner| owner.bytes).collect();
    assert_eq!(bytes, [6_192, 2_000]);
    assert_eq!(names(&locks), ["budgets.0", "budgets.1", TABLE_LOCK]);
}

#[test]
fn a_held_entry_binds_its_thread_to_the_entry_s_processor() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let a = enter(&fixture.host, &locks, A, 1).expect("the entry");
    let asked = RefCell::new(Vec::new());
    let taken = |processor: u32| {
        asked.borrow_mut().push(processor);
        Ok(None)
    };
    assert!(matches!(a.rebind(&taken), Ok(None)));
    assert_eq!(*asked.borrow(), [3]);
    let policy = |_: u32| Ok(Some(io::Error::from_raw_os_error(libc::EPERM)));
    let said = a
        .rebind(&policy)
        .expect("a bind whose policy the kernel refused");
    assert!(said.is_some_and(|line| line.contains("the kernel refused MPOL_LOCAL")));
    let failed = |_: u32| Err(io::Error::from_raw_os_error(libc::EINVAL));
    let refused = a.rebind(&failed).expect_err("a bind that failed");
    assert_eq!(kind(refused), ("bind", ErrorKind::InvalidInput));
}

fn asking(
    host: &Host,
    locks: &Path,
    owner: &str,
    (permitted, standing): (&[u32], u32),
    checks: usize,
) -> Result<OwnerBudgets, BudgetsRefusal> {
    let seating = Seating {
        permitted,
        standing,
        controller: None,
        arena: ARENA,
        checks,
        bind: &unbound,
    };
    OwnerBudgets::enter(host, locks, Path::new(owner), 1, &seating)
}

type Seats = (u32, Vec<u32>, Vec<u32>);

fn seats(entry: &OwnerBudgets) -> Seats {
    let seat = entry.seat();
    (
        seat.processor(),
        seat.checks().to_vec(),
        seat.recovery().to_vec(),
    )
}

fn alone(checks: &[u32]) -> String {
    let threads = checks.len();
    format!("body checks: {threads} of {threads} threads on processors of their own, {checks:?}")
}

fn shared(processor: u32, whose: &str) -> String {
    format!(
        "body checks: 0 of 2 threads on processors of their own; one thread runs on processor \
         {processor}, which the check file of {whose} names as well"
    )
}

#[test]
fn owners_of_a_local_drive_under_one_set_of_eight_take_check_processors_that_do_not_meet_while_the_set_holds_them()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4, 5, 6, 7];
    topology(host, &[(0, &permitted)]);
    let start = |owner: &str| asking(host, &locks, owner, (&permitted, AWAY), 2);
    let a = start(A).expect("the first of eight");
    let b = start(B).expect("five free processors that no check file names");
    assert_eq!(seats(&a), (7, vec![5, 6], vec![0, 1, 2, 3, 4]));
    assert_eq!(seats(&b), (4, vec![2, 3], vec![0, 1]));
    assert_eq!(a.seat().said()[1..], [alone(&[5, 6])]);
    assert_eq!(b.seat().said()[1..], [alone(&[2, 3])]);
    assert_eq!((a.seat().shares(), b.seat().shares()), (None, None));
    let lines = ["budgets.0.checks", "budgets.1.checks"];
    let lines = lines.map(|name| fs::read_to_string(locks.join(name)).unwrap());
    assert_eq!(lines, ["5 6\n", "2 3\n"]);
    let c = start(C).expect("two free processors that no check file names");
    assert_eq!(seats(&c), (1, vec![6], vec![0]));
    assert_eq!(c.seat().shares(), Some(A));
    assert_eq!(c.seat().said()[1..], [shared(6, A)]);
    let d = start(D).expect("one free processor that no check file names");
    assert_eq!(seats(&d), (0, vec![5], vec![2, 3, 6]));
    assert_eq!(
        d.seat().said()[1..],
        [
            shared(5, A),
            "the owner's recovery processors [2, 3, 6] are body-check processors of running owners: its \
             free processors hold no other"
                .to_owned()
        ]
    );
    let e = start(E).expect("four free processors, each a check processor");
    assert_eq!(seats(&e), (3, vec![6], vec![2, 5]));
    assert_eq!(e.seat().shares(), Some(format!("{A}, {C}").as_str()));
    assert_eq!(
        e.seat().said()[1],
        format!(
            "the owner's processor 3 is a body-check processor of {B}: each free processor this start \
             can take is one that a running owner's check file names"
        )
    );
    assert_eq!(
        names(&locks).len(),
        11,
        "five entries, five check files and the table's lock"
    );
}

#[test]
fn an_owner_of_two_nodes_takes_its_check_processors_on_its_own_node_first() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4, 5, 6, 7];
    topology(host, &[(0, &[0, 1, 2, 3]), (1, &[4, 5, 6, 7])]);
    let a = asking(host, &locks, A, (&permitted, 1), 3).expect("the first of eight");
    assert_eq!(
        seats(&a),
        (1, vec![2, 3, 7], vec![0, 4, 5, 6]),
        "a choice by the highest processor alone gives the owner 5, 6 and 7"
    );
    let b = asking(host, &locks, B, (&permitted, AWAY), 2).expect("node 1 holds no entry's bytes");
    assert_eq!(
        seats(&b),
        (6, vec![4, 5], vec![0]),
        "processor 7 is the first owner's check processor, and 4 and 5 stand on the owner's node"
    );
    assert_eq!(b.seat().node(), Some(1));
}

#[test]
fn an_owner_permitted_too_few_processors_starts_with_fewer_check_threads_and_says_how_many() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let two = asking(host, &locks, A, (&[0, 1], AWAY), 2).expect("two permitted processors");
    assert_eq!(seats(&two), (1, vec![], vec![0]));
    assert_eq!(
        two.seat().said()[1..],
        [
            "body checks: 0 of 2 threads: no processor is free for one beside the owner's and the one of \
          its recovery helpers"
        ]
    );
    assert_eq!(
        names(&locks),
        ["budgets.0", TABLE_LOCK],
        "an owner that takes no check processor links no file"
    );
    let three = asking(host, &locks, B, (&[4, 5, 6], AWAY), 2).expect("three permitted processors");
    assert_eq!(seats(&three), (6, vec![5], vec![4]));
    assert_eq!(
        three.seat().said()[1..],
        [
            "body checks: 1 of 2 threads on processors of their own, [5]: no further processor is free \
          beside the owner's and the one of its recovery helpers",
            "no check file stands beside the entry of /etc/kestrike-owner/a.conf: this start knows the \
          named body-check processors alone"
        ]
    );
    assert_eq!(
        fs::read_to_string(locks.join("budgets.1.checks")).unwrap(),
        "5\n"
    );
    let none = asking(host, &locks, C, (&[8, 9, 10], AWAY), 0).expect("a kind that asks no thread");
    assert_eq!(seats(&none), (10, vec![], vec![8, 9]));
    assert_eq!(none.seat().said().len(), 1, "{:?}", none.seat().said());
    assert_eq!(
        names(&locks).len(),
        5,
        "three entries, one check file and the lock"
    );
}

#[test]
fn an_owner_that_asks_one_check_thread_runs_it_on_a_processor_of_its_own_or_runs_none() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4];
    let start = |owner: &str| asking(host, &locks, owner, (&permitted, AWAY), 1);
    let a = start(A).expect("the first of five");
    let b = start(B).expect("three free processors that no check file names");
    let c = start(C).expect("one free processor that no check file names");
    assert_eq!(seats(&a), (4, vec![3], vec![0, 1, 2]));
    assert_eq!(seats(&b), (2, vec![1], vec![0]));
    assert_eq!(seats(&c), (0, vec![], vec![1, 3]));
    assert_eq!(c.seat().shares(), None);
    assert_eq!(
        c.seat().said()[1..],
        [
            "body checks: 0 of 1 threads: no processor is free for one beside the owner's and the one of \
          its recovery helpers",
            "the owner's recovery processors [1, 3] are body-check processors of running owners: its \
          free processors hold no other"
        ]
    );
    assert_eq!(
        names(&locks).len(),
        6,
        "three entries, two check files and the lock"
    );
}

fn earlier_beside(name: &[u8]) -> Option<u32> {
    earlier_number(name.strip_suffix(b".held")?)
}

#[test]
fn a_check_file_is_no_entry_to_a_build_that_writes_none_and_such_a_build_s_owner_names_no_check_processor()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4, 5, 6, 7];
    let a = asking(host, &locks, A, (&permitted, AWAY), 2).expect("the first of eight");
    assert_eq!(names(&locks), ["budgets.0", "budgets.0.checks", TABLE_LOCK]);
    let listed = |rule: fn(&[u8]) -> Option<u32>| -> Vec<String> {
        let listed = names(&locks).into_iter();
        listed
            .filter(|name| rule(name.as_bytes()).is_some())
            .collect()
    };
    assert_eq!(
        (listed(earlier_number), listed(earlier_beside)),
        (vec!["budgets.0".to_owned()], vec![]),
        "a standalone-entry build lists the entry alone and takes the check file for no file beside it"
    );
    let entry = fs::read_to_string(locks.join("budgets.0")).unwrap();
    assert_eq!(earlier_read(&entry), Some(((A.to_owned(), 1), Some(7))));

    let line = format!("2000 \"6\" {B}\n");
    assert!(earlier_read(&line).is_some());
    fs::write(locks.join("budgets.1"), &line).unwrap();
    let other = File::open(locks.join("budgets.1")).unwrap();
    other.lock().unwrap();
    let c = asking(host, &locks, C, (&permitted, AWAY), 2);
    let c = c.expect("beside a running owner of each build, the second with no check file");
    assert_eq!(
        seats(&c),
        (4, vec![2, 3], vec![0, 1]),
        "processors 7 and 6 are owners' own and 5 is a check processor of the first"
    );
    assert_eq!(
        c.seat().said()[1..],
        [
            alone(&[2, 3]),
            format!(
                "no check file stands beside the entry of {B}: this start knows the named body-check \
                 processors alone"
            )
        ]
    );
    drop((a, c, other));
}

#[test]
fn an_ended_owner_s_check_processors_are_free_and_its_check_file_is_removed_wherever_it_stands() {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let permitted = [0, 1, 2, 3, 4, 5, 6, 7];
    let start = |owner: &str| asking(host, &locks, owner, (&permitted, AWAY), 2);
    drop(start(A).expect("the owner that ends"));
    assert_eq!(
        names(&locks),
        ["budgets.0", "budgets.0.checks", TABLE_LOCK],
        "an ended owner's files stand until the next start"
    );
    let b = start(B).expect("every processor is free again");
    assert_eq!(seats(&b), (7, vec![5, 6], vec![0, 1, 2, 3, 4]));
    assert_eq!(b.seat().said().len(), 2, "{:?}", b.seat().said());
    // `start(D)` removes both unlocked check files and preserves the locked `budgets.1` entry.
    let line = format!("2000 \"4\" {C}\n");
    fs::write(locks.join("budgets.1"), &line).unwrap();
    let other = File::open(locks.join("budgets.1")).unwrap();
    other.lock().unwrap();
    fs::write(locks.join("budgets.1.checks"), "2 3\n").unwrap();
    fs::write(locks.join("budgets.9.checks"), "1\n").unwrap();
    let d = start(D).expect("an unlocked check file names no processor");
    assert_eq!(seats(&d), (3, vec![1, 2], vec![0]));
    assert_eq!(
        names(&locks),
        [
            "budgets.0",
            "budgets.0.checks",
            "budgets.1",
            "budgets.2",
            "budgets.2.checks",
            TABLE_LOCK
        ]
    );
    drop((b, d, other));
}

#[test]
fn a_check_file_that_does_not_link_or_an_entry_that_is_not_made_ends_the_start_with_the_table_as_it_was()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let a = asking(host, &locks, A, (&[0, 1, 2, 3], AWAY), 2).expect("the first owner");
    let stood = names(&locks);
    let taken = locks.join("budgets.1.checks");
    let bind = |_: u32| fs::write(&taken, "9\n").map(|()| None);
    let seating = Seating {
        permitted: &[4, 5, 6, 7],
        standing: AWAY,
        controller: None,
        arena: ARENA,
        checks: 2,
        bind: &bind,
    };
    let refused = OwnerBudgets::enter(host, &locks, Path::new(B), 1, &seating);
    let refused = refused.expect_err("a name the check file cannot take");
    let said = refused.to_string();
    assert!(said.contains("entry budgets.1.checks: "), "{said}");
    assert_eq!(kind(refused), ("table", ErrorKind::AlreadyExists));
    fs::remove_file(&taken).unwrap();
    assert_eq!(
        names(&locks),
        stood,
        "a start whose check file did not link makes no entry"
    );

    let entry = locks.join("budgets.1");
    let act = replay_control::ahead_of("budgetsSummed", move || fs::write(&entry, "").unwrap());
    let refused = asking(host, &locks, B, (&[4, 5, 6, 7], AWAY), 2);
    let refused = refused.expect_err("an entry at the start's own number");
    drop(act);
    assert_eq!(kind(refused), ("table", ErrorKind::AlreadyExists));
    fs::remove_file(locks.join("budgets.1")).unwrap();
    assert_eq!(
        names(&locks),
        stood,
        "a start whose entry was not made leaves no check file"
    );
    let b = asking(host, &locks, B, (&[4, 5, 6, 7], AWAY), 2).expect("the table as it was");
    assert_eq!(seats(&b), (7, vec![5, 6], vec![4]));
    drop((a, b));
}

#[test]
fn the_check_file_stands_in_the_table_whole_and_locked_ahead_of_the_entry_while_the_start_holds_the_table_s_lock()
 {
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    drop(enter(host, &locks, A, 1).expect("the start that makes the lock's entry"));
    let (table, seen) = (locks.clone(), std::rc::Rc::new(RefCell::new(None)));
    let saw = std::rc::Rc::clone(&seen);
    let act = replay_control::ahead_of("budgetsSummed", move || {
        let held = |name: &str| {
            let file = File::options().write(true).open(table.join(name)).unwrap();
            matches!(file.try_lock(), Err(TryLockError::WouldBlock))
        };
        let line = fs::read_to_string(table.join("budgets.0.checks")).unwrap();
        let locked = (held(TABLE_LOCK), held("budgets.0.checks"));
        *saw.borrow_mut() = Some((names(&table), line, locked));
    });
    let a = asking(host, &locks, A, (&[0, 1, 2, 3, 4, 5, 6, 7], AWAY), 2);
    drop(act);
    let a = a.expect("the first of eight");
    assert_eq!(
        seen.borrow_mut().take(),
        Some((
            vec!["budgets.0.checks".to_owned(), TABLE_LOCK.to_owned()],
            "5 6\n".to_owned(),
            (true, true)
        )),
        "a start that chooses its check processors behind its entry or behind the table's lock"
    );
    assert_eq!(seats(&a), (7, vec![5, 6], vec![0, 1, 2, 3, 4]));
}

#[test]
fn a_locked_check_file_reads_by_its_first_line_and_one_of_another_first_line_refuses_the_start() {
    let long = format!("5\n{}\n", "l".repeat(4_096));
    let refused: [(&str, &[u8]); 13] = [
        ("an empty file", b""),
        ("no line feed", b"5 6"),
        ("an empty line", b"\n"),
        ("two spaces between two processors", b"5  6\n"),
        ("a space behind the last processor", b"5 6 \n"),
        (
            "a processor of another spelling than its canonical decimal",
            b"05 6\n",
        ),
        ("a processor beyond 32 bits", b"4294967296\n"),
        ("processors in falling order", b"6 5\n"),
        ("a processor named twice", b"5 5\n"),
        ("a word", b"five\n"),
        ("a later line with no line feed", b"5 6\nlater"),
        ("a later line with a control byte", b"5 6\nla\tter\n"),
        ("a file above its bound", long.as_bytes()),
    ];
    for (row, text) in refused {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let _a = enter(&fixture.host, &locks, A, 1).expect("the first owner");
        fs::write(locks.join("budgets.0.checks"), text).unwrap();
        let beside = File::open(locks.join("budgets.0.checks")).unwrap();
        beside.lock().unwrap();
        let refused = enter(&fixture.host, &locks, B, 1).expect_err(row);
        let said = refused.to_string();
        assert_eq!(kind(refused), ("table", ErrorKind::InvalidData), "{row}");
        assert!(
            said.contains("entry budgets.0: ") && said.contains("budgets.0.checks"),
            "{row}: {said}"
        );
        assert_eq!(
            names(&locks),
            ["budgets.0", "budgets.0.checks", TABLE_LOCK],
            "{row}"
        );
    }
    let taken: [(&str, &str, u32); 3] = [
        ("one processor", "2\n", 1),
        ("two processors", "1 2\n", 0),
        (
            "a first line of processors and later lines",
            "1 2\nlater 7\n\nlines\n",
            0,
        ),
    ];
    for (row, text, free) in taken {
        let (fixture, locks) = host("MemTotal: 8 kB\n");
        let _a = enter(&fixture.host, &locks, A, 1).expect("the first owner");
        fs::write(locks.join("budgets.0.checks"), text).unwrap();
        let beside = File::open(locks.join("budgets.0.checks")).unwrap();
        beside.lock().unwrap();
        let b = enter(&fixture.host, &locks, B, 1).expect(row);
        assert_eq!(
            b.seat().processor(),
            free,
            "{row}: processor 3 is the first owner's own, and the start takes the highest that the file leaves"
        );
    }
}

/// A volume of the least operations that ask a body-check thread and of 4,194,304,000 stated bytes a second asks
/// one, and two owners of such volumes can stand under one permitted set.
#[test]
fn two_owners_of_fast_ebs_volumes_under_one_permitted_set_check_on_processors_apart_or_the_second_runs_no_thread()
 {
    use crate::storage::AttachShape;
    let least = Some(AttachShape::BODY_CHECK_OPERATIONS);
    let asked = AttachShape::body_checkers(super::DeviceKind::Ebs, least, Some(4_194_304_000));
    assert_eq!(asked, 1);
    let (fixture, locks) = host("MemTotal: 8 kB\n");
    let host = &fixture.host;
    let six = [0, 1, 2, 3, 4, 5];
    let a = asking(host, &locks, A, (&six, AWAY), asked).expect("the first of six");
    let b = asking(host, &locks, B, (&six, AWAY), asked).expect("four free processors");
    assert_eq!(seats(&a), (5, vec![4], vec![0, 1, 2, 3]));
    assert_eq!(
        seats(&b),
        (3, vec![2], vec![0, 1]),
        "a second owner that polls on 4 or checks on 4 shares the first owner's check processor"
    );
    drop((a, b));
    let four = [0, 1, 2, 3];
    let c = asking(host, &locks, C, (&four, AWAY), asked).expect("the first of four");
    let d = asking(host, &locks, D, (&four, AWAY), asked).expect("two free processors");
    assert_eq!(seats(&c), (3, vec![2], vec![0, 1]));
    assert_eq!(seats(&d), (1, vec![], vec![0]));
    assert_eq!(d.seat().shares(), None);
    assert_eq!(
        d.seat().said()[1..],
        [
            "body checks: 0 of 1 threads: no processor is free for one beside the owner's and the one of \
          its recovery helpers"
        ]
    );
}

/// The table's rule of names, which its scan and the lab provision's admission share. An entry's name is
/// `budgets.` and a canonical decimal `u32`, the name of a file beside an entry is that name with `.held` or
/// `.checks` behind it, and no other name is the table's: the table's lock, a number with a sign, a leading
/// zero or one above `u32::MAX`, another suffix, two suffixes, another case and a name with a byte ahead
/// of it or behind it. A rule that took a prefix alone would take the lock's name for an entry, and the
/// scan would unlink it.
#[test]
fn the_table_s_rule_takes_an_entry_s_name_and_the_two_names_beside_it_and_no_other() {
    let taken = [
        "budgets.0",
        "budgets.7",
        "budgets.4294967295",
        "budgets.7.held",
        "budgets.7.checks",
    ];
    for name in taken {
        assert!(OwnerBudgets::scans(name.as_bytes()), "{name}");
    }
    let left = [
        TABLE_LOCK,
        "budgets.",
        "budgets.07",
        "budgets.+7",
        "budgets.4294967296",
        "budgets.7.tmp",
        "budgets.7.held.checks",
        "budgets.7.HELD",
        "Budgets.7",
        "xbudgets.7",
        "budgets.7 ",
        "budgets.x",
    ];
    for name in left {
        assert!(!OwnerBudgets::scans(name.as_bytes()), "{name:?}");
    }
}
