use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{Proc, ended_by, filesystem, identified, scanned, whole};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::mkfifo;

const ROOT: &str = "25 1 0:24 / / rw,relatime - xfs /dev/root rw";

fn at_proc(id: u64, parent: u64, kind: &str, options: &str) -> String {
    format!("{id} {parent} 0:{id} / /proc rw,nosuid - {kind} {kind} {options}")
}

/// `planted` makes the directory `name` of `scratch` in the shape of the root of a procfs: its
/// `self/mountinfo` holds `table`.
fn planted(scratch: &Scratch, name: &str, table: &[u8]) -> PathBuf {
    let root = scratch.0.join(name);
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(root.join("self"))
        .expect("the root is made");
    std::fs::write(root.join("self/mountinfo"), table).expect("the table is written");
    root
}

/// `kind` returns the filesystem type of `root`. A scan of a root in the scratch directory
/// takes it as the type that the root's table must stand on.
fn kind(root: &Path) -> io::Result<i128> {
    filesystem(&std::fs::File::open(root)?)
}

/// `whole_at` returns the answer of `whole` for the table that `root` holds.
fn whole_at(root: &Path, mount: u64) -> io::Result<()> {
    whole(&Proc::opened(root, kind(root)?)?, mount)
}

fn judged(scratch: &Scratch, name: &str, lines: &[String], mount: u64) -> io::Result<()> {
    let table = lines.join("\n") + "\n";
    whole_at(&planted(scratch, name, table.as_bytes()), mount)
}

/// The worker thread confines the `waitid` filter to one `ended_by` read.
#[test]
fn a_state_read_that_waitid_interrupts_at_every_call_reads_as_unknown() {
    let (sent, taken) = mpsc::channel();
    thread::spawn(move || {
        crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
        let deadline = Instant::now() + Duration::from_secs(1);
        let _ = sent.send(ended_by(std::process::id(), deadline));
    });
    let answer = taken.recv_timeout(Duration::from_secs(10));
    assert_eq!(
        answer,
        Ok(None),
        "the read of a waitid that EINTR answers at each call"
    );
}

#[test]
fn an_empty_pass_is_taken_only_from_a_procfs_that_lists_every_process() {
    let scratch = Scratch::new("reach-hold");
    let proc = |options: &str| at_proc(26, 25, "proc", options);
    let legs = [
        (vec![ROOT.to_owned(), proc("rw")], true),
        (vec![proc("rw,hidepid=0")], true),
        (vec![proc("rw,hidepid=off,subset=pid")], true),
        (vec![proc("rw,hidepid=1")], true),
        (vec![proc("rw,hidepid=noaccess")], true),
        (vec![proc("rw,hidepid=invisible")], false),
        (vec![proc("rw,hidepid=2")], false),
        (vec![proc("rw,hidepid=ptraceable")], false),
        (vec![proc("rw,hidepid=4")], false),
        (vec![proc("rw,hidepid=10")], false),
        (vec![proc("rw,hidepid=other")], false),
        (vec![proc("rw,hidepid=noaccess,hidepid=invisible")], false),
        (vec![proc("rw,hidepid=invisible,hidepid=noaccess")], false),
        (vec![at_proc(26, 25, "tmpfs", "rw")], false),
        (vec![proc("rw"), "28 25 0:27 / /x rw".to_owned()], false),
        (
            vec![
                proc("rw"),
                "+27 25 0:27 / /mnt rw - tmpfs tmpfs rw".to_owned(),
            ],
            false,
        ),
        (
            vec![
                proc("rw"),
                "27 2x 0:27 / /mnt rw - tmpfs tmpfs rw".to_owned(),
            ],
            false,
        ),
    ];
    for (at, (lines, accepted)) in legs.iter().enumerate() {
        let read = judged(&scratch, &format!("mountinfo-{at}"), lines, 26);
        assert_eq!(read.is_ok(), *accepted, "{lines:?}: {read:?}");
    }
    let absent = whole_at(&scratch.0.join("absent"), 26).expect_err("an absent root");
    assert_eq!(absent.kind(), io::ErrorKind::NotFound, "{absent}");
    let bare = planted(&scratch, "bare", b"");
    std::fs::remove_file(bare.join("self/mountinfo")).expect("the table is removed");
    let absent = whole_at(&bare, 26).expect_err("a root with no table");
    assert_eq!(absent.kind(), io::ErrorKind::NotFound, "{absent}");
    let named = format!("{}: ", bare.join("self/mountinfo").display());
    assert!(absent.to_string().starts_with(&named), "{absent}");
}

/// The kernel writes a type, a source and superblock options behind the `-` field of a row and
/// no field behind them. A source that is the empty string leaves two spaces behind the type.
#[test]
fn a_row_is_refused_for_an_empty_type_for_empty_options_and_for_a_field_behind_its_options() {
    let scratch = Scratch::new("reach-hold-fields");
    let entry = at_proc(26, 25, "proc", "rw");
    let alone = judged(&scratch, "premise", std::slice::from_ref(&entry), 26);
    assert!(alone.is_ok(), "premise: the whole row: {alone:?}");
    let tails = [
        ("an empty type", "  proc rw"),
        ("an empty type and an empty source", "   rw"),
        ("empty options behind a space", " proc proc "),
        ("empty options behind an empty source", " proc  "),
        ("no options", " proc proc"),
        ("a field behind the options", " proc proc rw extra"),
        (
            "a field behind the options of an empty source",
            " proc  rw extra",
        ),
        ("a space behind the options", " proc proc rw "),
    ];
    let mut wrong = Vec::new();
    for (at, (what, tail)) in tails.into_iter().enumerate() {
        let judged_row = format!("26 25 0:26 / /proc rw,nosuid -{tail}");
        let elsewhere = format!("27 25 0:27 / /mnt rw,nosuid -{tail}");
        let tables = [
            ("at /proc", vec![judged_row]),
            ("elsewhere", vec![entry.clone(), elsewhere]),
        ];
        for (place, lines) in tables {
            let read = judged(&scratch, &format!("mountinfo-{at}"), &lines, 26);
            let named =
                matches!(&read, Err(error) if error.to_string().contains("a malformed entry: "));
            if !named {
                wrong.push(format!("{what}, {place}: {read:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_row_with_an_empty_source_is_an_entry() {
    let scratch = Scratch::new("reach-hold-empty-source");
    let at =
        |kind: &str, options: &str| format!("26 25 0:26 / /proc rw,nosuid - {kind}  {options}");
    let elsewhere = "27 25 0:27 / /mnt rw,nosuid - tmpfs  rw,size=64k".to_owned();
    let legs = [
        (vec![at("proc", "rw")], None),
        (vec![at_proc(26, 25, "proc", "rw"), elsewhere], None),
        (vec![at("tmpfs", "rw")], Some("is of type tmpfs")),
        (
            vec![at("proc", "rw,hidepid=2")],
            Some("is mounted with hidepid=2"),
        ),
    ];
    let mut wrong = Vec::new();
    for (leg, (lines, refusal)) in legs.into_iter().enumerate() {
        let read = judged(&scratch, &format!("mountinfo-{leg}"), &lines, 26);
        let held = match (&read, refusal) {
            (Ok(()), None) => true,
            (Err(error), Some(text)) => error.to_string().contains(text),
            _ => false,
        };
        if !held {
            wrong.push(format!("{lines:?}, expected {refusal:?}: {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Each stack holds a covered mount and the mount over it, whose parent ID is the covered
/// mount's ID. The scan's `statx` reads the mount on top, so each leg judges by the covering
/// mount's ID.
#[test]
fn the_covering_mount_at_proc_is_judged_in_either_order_of_the_two_entries() {
    let scratch = Scratch::new("reach-hold-stack");
    let (open, hiding) = ("rw", "rw,hidepid=invisible");
    let stacks = [
        ((26, 25, "proc", open), (27, 26, "tmpfs", open), false),
        ((26, 25, "proc", hiding), (27, 26, "proc", open), true),
        ((26, 25, "proc", open), (27, 26, "proc", hiding), false),
        ((27, 25, "proc", open), (26, 27, "tmpfs", open), false),
        ((27, 25, "proc", hiding), (26, 27, "proc", open), true),
        ((27, 25, "proc", open), (26, 27, "proc", hiding), false),
    ];
    let entry =
        |(id, parent, kind, options): (u64, u64, &str, &str)| at_proc(id, parent, kind, options);
    let mut wrong = Vec::new();
    for (at, (covered, covering, accepted)) in stacks.into_iter().enumerate() {
        let orders = [
            [ROOT.to_owned(), entry(covering), entry(covered)],
            [ROOT.to_owned(), entry(covered), entry(covering)],
        ];
        for (order, lines) in orders.iter().enumerate() {
            let name = format!("mountinfo-{at}-{order}");
            let read = judged(&scratch, &name, lines, covering.0);
            if read.is_ok() != accepted {
                wrong.push(format!("{lines:?} under {}: {read:?}", covering.0));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_table_without_exactly_one_entry_to_judge_at_proc_is_refused() {
    let scratch = Scratch::new("reach-hold-choice");
    let open = |id: u64, parent: u64| at_proc(id, parent, "proc", "rw");
    let root = ROOT.to_owned();
    let legs = [
        (vec![root.clone()], 26, "no entry"),
        (vec![root.clone(), open(26, 25)], 99, "no entry"),
        (vec![root.clone(), open(26, 25)], 25, "no entry"),
        (
            vec![root.clone(), open(26, 25), open(26, 25)],
            26,
            "more than one entry",
        ),
        (
            vec![root.clone(), open(26, 27), open(27, 26)],
            28,
            "no entry",
        ),
    ];
    let mut wrong = Vec::new();
    for (at, (lines, mount, count)) in legs.iter().enumerate() {
        let read = judged(&scratch, &format!("mountinfo-{at}"), lines, *mount);
        let reason = format!("{count} at /proc with the mount ID {mount}");
        let named = matches!(&read, Err(error) if error.to_string().contains(&reason));
        if !named {
            wrong.push(format!("{lines:?} under {mount}: {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let hiding = at_proc(27, 25, "proc", "rw,hidepid=invisible");
    let pair = [root, open(26, 25), hiding];
    let read = judged(&scratch, "mountinfo-pair", &pair, 26);
    assert!(read.is_ok(), "the mount ID of the open procfs: {read:?}");
    let read = judged(&scratch, "mountinfo-pair", &pair, 27);
    assert!(read.is_err(), "the mount ID of the hiding procfs: {read:?}");
}

/// `entry_26` is a procfs at `/proc` with the mount ID 26, which `whole` accepts alone.
fn entry_26() -> &'static [u8] {
    b"26 25 0:25 / /proc rw,nosuid - proc proc rw,hidepid=noaccess\n"
}

/// Each case in `refused` pairs the accepted `entry` with one line containing invalid UTF-8, so
/// a reader that skips that line accepts the table. Each table is judged under the mount ID 26
/// and under 27, the ID of the covering rows, which a reader that checks the rows it does not
/// judge alone accepts under 27.
#[test]
fn a_mount_table_line_that_is_no_utf_8_is_judged_and_not_skipped() {
    let scratch = Scratch::new("reach-hold-raw");
    let raw = |name: &str, bytes: &[u8]| whole_at(&planted(&scratch, name, bytes), 26);
    let covering = [entry_26(), b"27 26 0:26 / /proc rw - proc proc rw\n"].concat();
    let covering = planted(&scratch, "mountinfo-raw-covering", &covering);
    for mount in [26, 27] {
        let read = whole_at(&covering, mount);
        assert!(
            read.is_ok(),
            "premise: a covering procfs at `/proc` in valid text, under the mount ID {mount}: {read:?}"
        );
    }
    let passed = |read: &io::Result<()>| read.is_ok();
    let entry = entry_26();
    let read = raw("mountinfo-raw-entry", entry);
    assert!(passed(&read), "premise: the procfs alone: {read:?}");
    let elsewhere = [b"27 25 0:26 / /mnt/\xff rw - tmpfs tmpfs rw\n", entry].concat();
    let read = raw("mountinfo-raw-elsewhere", &elsewhere);
    assert!(
        passed(&read),
        "a mount point elsewhere that is no UTF-8: {read:?}"
    );
    let point = [entry, b"27 25 0:26 / /proc\xff rw - tmpfs tmpfs rw\n"].concat();
    let read = raw("mountinfo-raw-point", &point);
    assert!(
        passed(&read),
        "a later mount point of `/proc` and a byte that is no UTF-8: {read:?}"
    );
    let long = [
        entry,
        b"27 25 0:26 / /mnt/",
        &[0xff; 600_000][..],
        b" rw - tmpfs tmpfs rw\n",
    ]
    .concat();
    let read = raw("mountinfo-raw-long", &long);
    assert!(passed(&read), "a table inside its bound in bytes: {read:?}");
    let hiding = [
        &b"27 25 0:26 / /mnt/\xff rw - tmpfs tmpfs rw\n"[..],
        b"26 25 0:25 / /proc rw,nosuid - proc proc rw,hidepid=invisible\n",
    ]
    .concat();
    let read = raw("mountinfo-raw-read", &hiding);
    let named = matches!(&read, Err(error) if error.to_string().contains("hidepid=invisible"));
    assert!(
        named,
        "a hiding procfs behind a mount point elsewhere that is no UTF-8: {read:?}"
    );
    let refused: [(&str, &[u8]); 10] = [
        (
            "a covering procfs at `/proc` whose source is no UTF-8",
            b"27 26 0:26 / /proc rw - proc \xff rw\n",
        ),
        (
            "a covering procfs at `/proc` whose per-mount options are no UTF-8",
            b"27 26 0:26 / /proc rw,\xff - proc proc rw\n",
        ),
        (
            "a covering procfs at `/proc` whose superblock options are no UTF-8",
            b"27 26 0:26 / /proc rw - proc proc rw,\xff\n",
        ),
        (
            "a later mount at `/proc` of another type whose source is no UTF-8",
            b"27 26 0:26 / /proc rw - tmpfs \xff rw\n",
        ),
        (
            "a malformed entry elsewhere that is no UTF-8",
            b"27 25 0:26 / /mnt/\xff rw\n",
        ),
        (
            "a covered procfs at `/proc` whose source is no UTF-8",
            b"25 1 0:24 / /proc rw - proc \xff rw\n",
        ),
        (
            "a mount under `/proc/` whose mount point is no UTF-8",
            b"27 26 0:26 / /proc/\xff rw - tmpfs tmpfs rw\n",
        ),
        (
            "a mount under `/proc/` whose source is no UTF-8",
            b"27 26 0:26 / /proc/sys rw - tmpfs \xff rw\n",
        ),
        (
            "a mount under `/proc/` whose per-mount options are no UTF-8",
            b"27 26 0:26 / /proc/sys rw,\xff - tmpfs tmpfs rw\n",
        ),
        (
            "a mount under `/proc/` whose superblock options are no UTF-8",
            b"27 26 0:26 / /proc/sys rw - tmpfs tmpfs rw,\xff\n",
        ),
    ];
    let accepted: Vec<&str> = refused
        .iter()
        .enumerate()
        .filter(|(at, (_, line))| {
            let name = format!("mountinfo-raw-refused-{at}");
            let root = planted(&scratch, &name, &[entry, line].concat());
            [26, 27].iter().any(|mount| whole_at(&root, *mount).is_ok())
        })
        .map(|(_, (what, _))| *what)
        .collect();
    assert!(accepted.is_empty(), "accepted: {accepted:?}");
}

#[test]
fn a_mount_at_or_below_the_directory_of_a_process_is_refused() {
    let scratch = Scratch::new("reach-hold-process");
    let entry = at_proc(26, 25, "proc", "rw");
    let legs = [
        ("/proc/4321", false),
        ("/proc/4321/stat", false),
        ("/proc/1/task/1/stat", false),
        ("/proc/0", false),
        ("/proc/sys/fs/binfmt_misc", true),
        ("/proc/sys", true),
        ("/proc/4321x", true),
        ("/proc/x4321", true),
        ("/proc/bus/4321", true),
        ("/mnt/proc/4321", true),
    ];
    let mut wrong = Vec::new();
    for (point, accepted) in legs {
        let under = format!("27 26 0:27 / {point} rw - tmpfs tmpfs rw");
        let lines = [ROOT.to_owned(), entry.clone(), under];
        let read = judged(&scratch, "mountinfo", &lines, 26);
        if read.is_ok() != accepted {
            wrong.push(format!("{point}: {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_mount_table_that_ends_inside_an_entry_is_refused() {
    let scratch = Scratch::new("reach-hold-cut");
    let entry = at_proc(26, 25, "proc", "rw");
    let ended = planted(&scratch, "ended", format!("{entry}\n").as_bytes());
    let ended = whole_at(&ended, 26);
    assert!(ended.is_ok(), "premise: the whole entry: {ended:?}");
    let cut = planted(&scratch, "cut", entry.as_bytes());
    let error = whole_at(&cut, 26).expect_err("an entry with no line feed");
    assert!(
        error.to_string().contains("ends inside an entry"),
        "{error}"
    );
}

/// `sized` returns a table of `length` bytes that ends on a whole entry: a procfs at `/proc` and
/// a mount elsewhere whose mount point takes the bytes that are left.
fn sized(length: usize) -> Vec<u8> {
    let entry = &b"26 25 0:25 / /proc rw,nosuid - proc proc rw\n"[..];
    let (head, tail) = (&b"27 25 0:26 / /mnt/"[..], &b" rw - tmpfs tmpfs rw\n"[..]);
    let name = vec![b'x'; length - entry.len() - head.len() - tail.len()];
    let table = [entry, head, &name, tail].concat();
    assert_eq!(table.len(), length, "premise: the table's length");
    table
}

/// The larger table extends the second mount point by one byte, so both tables end on a whole
/// entry and the larger one crosses the 1 MiB bound.
#[test]
fn a_mount_table_of_1_mib_is_read_and_one_byte_more_is_refused_for_its_length() {
    let scratch = Scratch::new("reach-hold-bound");
    let full = whole_at(&planted(&scratch, "full", &sized(1 << 20)), 26);
    assert!(full.is_ok(), "a table of 1,048,576 bytes: {full:?}");
    let over = planted(&scratch, "over", &sized((1 << 20) + 1));
    let error = whole_at(&over, 26).expect_err("a table of 1,048,577 bytes");
    assert!(
        error.to_string().contains("holds more than 1048576 bytes"),
        "the refusal names the bound: {error}"
    );
}

/// One descriptor of `/proc` gives the mount ID, through `statx`, and the mount table, which
/// must hold that ID in the first field of exactly one entry, whose fifth field (the mount
/// point) must equal `/proc`.
#[test]
fn the_mount_id_of_proc_is_the_first_field_of_one_entry_at_proc_in_the_mount_table() {
    let procfs = i128::from(libc::PROC_SUPER_MAGIC);
    let proc = Proc::opened(Path::new("/proc"), procfs).expect("/proc opens with a mount ID");
    let id = proc.mount.to_string();
    let mut table = Vec::new();
    let mut opened = proc.table().expect("the mount table opens");
    opened
        .read_to_end(&mut table)
        .expect("the mount table is read");
    let points: Vec<&[u8]> = table
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let mut fields = line.split(|byte| *byte == b' ');
            let held = fields.next() == Some(id.as_bytes());
            fields.nth(3).filter(|_| held)
        })
        .collect();
    assert_eq!(
        points,
        [&b"/proc"[..]],
        "the mount points of the entries with the mount ID {id}"
    );
    let scratch = Scratch::new("reach-hold-mount");
    let absent = scratch.0.join("absent");
    let error = Proc::opened(&absent, procfs)
        .err()
        .expect("a root that names no entry");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    let named = format!("{}: ", absent.display());
    assert!(error.to_string().starts_with(&named), "{error}");
}

/// `rooted` makes a root in the shape of a procfs whose `self/status` names this process alone
/// and whose mount table holds one procfs at `/proc` with the mount ID that `statx` gives for
/// the root, plus `skew`. A scan of the root with `skew` 0 finds no member of group 7.
/// `rooted` returns the root and that mount ID.
fn rooted(scratch: &Scratch, skew: u64) -> (PathBuf, u64) {
    let root = planted(scratch, "proc", b"");
    let own = std::process::id();
    std::fs::write(root.join("self/status"), format!("NStgid:\t{own}\n"))
        .expect("the status is written");
    let id = Proc::opened(&root, 0)
        .map(|proc| proc.mount)
        .expect("statx answers for the root with a mount ID");
    let table = at_proc(id + skew, 25, "proc", "rw") + "\n";
    std::fs::write(root.join("self/mountinfo"), table).expect("the table is written");
    (root, id)
}

/// `within` returns the answer of a scan of `root` for group 7, which a worker thread takes
/// behind `first`, with each error as its kind and its text. The scan takes the type of the
/// root's own filesystem as the type of its table. `within` panics where the scan runs for 10
/// seconds.
fn within(
    root: &Path,
    first: impl FnOnce() + Send + 'static,
) -> Result<bool, (io::ErrorKind, String)> {
    let kind = kind(root).expect("premise: the type of the root's filesystem");
    let (root, own) = (root.to_owned(), std::process::id());
    let (sent, taken) = mpsc::channel();
    thread::spawn(move || {
        first();
        let read = scanned(&root, kind, own, 7);
        let _ = sent.send(read.map_err(|error| (error.kind(), error.to_string())));
    });
    taken
        .recv_timeout(Duration::from_secs(10))
        .expect("the scan returns inside 10 seconds")
}

/// The worker thread confines the `statx` filter to one scan.
#[test]
fn a_scan_is_refused_where_statx_fails_for_its_root() {
    let scratch = Scratch::new("reach-hold-scan");
    let (root, _) = rooted(&scratch, 0);
    let read = within(&root, || {});
    assert_eq!(read, Ok(false), "premise: the scan where statx answers");
    let read = within(&root, || {
        crate::process_support::call_answered(libc::SYS_statx, libc::EPERM);
    });
    let (kind, text) = read.expect_err("a scan whose statx fails");
    assert_eq!(kind, io::ErrorKind::PermissionDenied, "{text}");
    assert!(text.contains("the mount of"), "{text}");
}

#[test]
fn a_scan_is_refused_where_the_table_holds_another_mount_id_at_proc_than_statx_gives() {
    let scratch = Scratch::new("reach-hold-id");
    let (root, id) = rooted(&scratch, 1);
    let (kind, text) = within(&root, || {}).expect_err("a table with another mount ID");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    let reason = format!("no entry at /proc with the mount ID {id}");
    assert!(text.contains(&reason), "{text}");
}

/// The table holds two rows at `/proc`: one with the mount ID that `statx` gives for the root
/// and one with the next ID. The scan judges the row of the root's ID, so it passes where the
/// other row hides processes and is refused where the root's own row hides them.
#[test]
fn a_scan_judges_the_row_at_proc_that_holds_the_mount_id_of_statx() {
    let scratch = Scratch::new("reach-hold-rows");
    let (root, id) = rooted(&scratch, 0);
    let rows = |own: &str, other: &str| {
        let rows = [
            at_proc(id, 25, "proc", own),
            at_proc(id + 1, id, "proc", other),
        ];
        std::fs::write(root.join("self/mountinfo"), rows.join("\n") + "\n")
            .expect("the table is written");
    };
    rows("rw", "rw,hidepid=invisible");
    let read = within(&root, || {});
    assert_eq!(read, Ok(false), "the row of the other mount ID hides");
    rows("rw,hidepid=invisible", "rw");
    let (kind, text) = within(&root, || {}).expect_err("the row of the root's mount ID hides");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    assert!(text.contains("mounted with hidepid=invisible"), "{text}");
}

/// `self` of the root is a symbolic link to `/proc/self`, so the table that the scan opens
/// below its root is the host's own, a regular file on another mount than the root, as a file
/// is that a mount puts over the table's name.
#[test]
fn a_scan_is_refused_where_the_table_stands_on_another_mount_than_its_root() {
    let scratch = Scratch::new("reach-hold-other");
    let (root, id) = rooted(&scratch, 0);
    std::fs::remove_dir_all(root.join("self")).expect("the directory is removed");
    std::os::unix::fs::symlink("/proc/self", root.join("self")).expect("the link is made");
    let (kind, text) = within(&root, || {}).expect_err("a table on another mount");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    let table = root.join("self/mountinfo");
    let named = format!("{}: the table stands on the mount ", table.display());
    assert!(text.starts_with(&named), "{text}");
    let other = format!(", and {} on the mount {id}", root.display());
    assert!(text.ends_with(&other), "{text}");
}

/// The root stands in the scratch directory, on a filesystem that is no procfs, as a regular
/// file does that a mount puts over the table's name.
#[test]
fn a_scan_is_refused_where_the_table_stands_on_no_procfs() {
    let scratch = Scratch::new("reach-hold-type");
    let (root, _) = rooted(&scratch, 0);
    let read = within(&root, || {});
    assert_eq!(
        read,
        Ok(false),
        "premise: the scan under the root's own type"
    );
    let procfs = i128::from(libc::PROC_SUPER_MAGIC);
    let error = scanned(&root, procfs, std::process::id(), 7)
        .expect_err("a table on a filesystem that is no procfs");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    let text = error.to_string();
    assert!(
        text.contains("the table stands on a filesystem of type "),
        "{text}"
    );
    assert!(
        text.ends_with("and a scan takes one of type 0x9fa0"),
        "{text}"
    );
}

/// A blocking open of a FIFO waits for a writer, and this FIFO has none.
#[test]
fn a_fifo_at_the_mount_table_s_name_fails_a_scan_inside_its_bound() {
    let scratch = Scratch::new("reach-hold-fifo");
    let (root, _) = rooted(&scratch, 0);
    let table = root.join("self/mountinfo");
    std::fs::remove_file(&table).expect("the table is removed");
    mkfifo(&table);
    let (kind, text) = within(&root, || {}).expect_err("a FIFO is no mount table");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    let refusal = format!("{}: the table is no regular file", table.display());
    assert_eq!(text, refusal);
}

/// A lookup by path follows a symbolic link to the root, where the scan's own open refuses it.
#[test]
fn a_scan_is_refused_where_its_root_is_a_symbolic_link_or_no_directory() {
    let scratch = Scratch::new("reach-hold-link");
    let (root, _) = rooted(&scratch, 0);
    let read = within(&root, || {});
    assert_eq!(read, Ok(false), "premise: the scan of the root itself");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&root, &link).expect("the link is made");
    let file = root.join("self/mountinfo");
    for other in [link, file] {
        let (_, text) = within(&other, || {}).expect_err("a root that is no directory itself");
        let named = format!("{}: ", other.display());
        assert!(text.starts_with(&named), "{text}");
    }
}

/// `answered` returns a `statx` answer with the mount ID 26, whose mask holds `mask`.
fn answered(mask: u32) -> libc::statx {
    // SAFETY: all-zero bytes are a valid `statx`, a C structure of integers.
    let mut found: libc::statx = unsafe { std::mem::zeroed() };
    found.stx_mask = mask;
    found.stx_mnt_id = 26;
    found
}

#[test]
fn a_statx_answer_with_no_mount_id_in_its_mask_is_refused() {
    let root = Path::new("/proc");
    let read = identified(root, Ok(answered(libc::STATX_MNT_ID | libc::STATX_INO)));
    assert_eq!(read.ok(), Some(26), "an answer whose mask holds the ID");
    let error = identified(root, Ok(answered(libc::STATX_INO)))
        .expect_err("an answer whose mask holds no mount ID");
    assert_eq!(error.kind(), io::ErrorKind::Unsupported, "{error}");
    let text = error.to_string();
    assert_eq!(text, "the mount of /proc: statx reports no mount ID");
    let failed = io::Error::from_raw_os_error(libc::EACCES);
    let error = identified(root, Err(failed)).expect_err("a statx that fails");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    assert!(
        error.to_string().starts_with("the mount of /proc: "),
        "{error}"
    );
}
