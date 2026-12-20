use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::{ended_by, identified, mounted, scanned, whole};
use crate::paths::tests::Scratch;

const ROOT: &str = "25 1 0:24 / / rw,relatime - xfs /dev/root rw";

fn at_proc(id: u64, parent: u64, kind: &str, options: &str) -> String {
    format!("{id} {parent} 0:{id} / /proc rw,nosuid - {kind} {kind} {options}")
}

fn judged(scratch: &Scratch, name: &str, lines: &[String], mount: u64) -> io::Result<()> {
    let table = scratch.0.join(name);
    std::fs::write(&table, lines.join("\n") + "\n").expect("the table is written");
    whole(&table, mount)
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
    let absent = whole(&scratch.0.join("absent"), 26);
    assert!(absent.is_err(), "an absent table: {absent:?}");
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

/// Each case in `refused` pairs the accepted `entry` with one line containing invalid UTF-8, so
/// a reader that skips that line accepts the table.
#[test]
fn a_mount_table_line_that_is_no_utf_8_is_judged_and_not_skipped() {
    let scratch = Scratch::new("reach-hold-raw");
    let raw = |name: &str, bytes: &[u8]| {
        let table = scratch.0.join(name);
        std::fs::write(&table, bytes).expect("the table is written");
        whole(&table, 26)
    };
    let passed = |read: &io::Result<()>| read.is_ok();
    let entry = &b"26 25 0:25 / /proc rw,nosuid - proc proc rw,hidepid=noaccess\n"[..];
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
            raw(&name, &[entry, line].concat()).is_ok()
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
    let table = scratch.0.join("mountinfo");
    let entry = at_proc(26, 25, "proc", "rw");
    std::fs::write(&table, format!("{entry}\n")).expect("the table is written");
    let read = whole(&table, 26);
    assert!(read.is_ok(), "premise: the whole entry: {read:?}");
    std::fs::write(&table, &entry).expect("the table is written");
    let error = whole(&table, 26).expect_err("an entry with no line feed");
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
    let full = scratch.0.join("mountinfo-full");
    std::fs::write(&full, sized(1 << 20)).expect("the table is written");
    let read = whole(&full, 26);
    assert!(read.is_ok(), "a table of 1,048,576 bytes: {read:?}");
    let over = scratch.0.join("mountinfo-over");
    std::fs::write(&over, sized((1 << 20) + 1)).expect("the table is written");
    let error = whole(&over, 26).expect_err("a table of 1,048,577 bytes");
    assert!(
        error.to_string().contains("holds more than 1048576 bytes"),
        "the refusal names the bound: {error}"
    );
}

/// `mounted` obtains the mount ID for `/proc` from `statx`; `/proc/self/mountinfo` must expose
/// that ID in the first field of exactly one entry, whose fifth field (the mount point) must
/// equal `/proc`.
#[test]
fn the_mount_id_of_proc_is_the_first_field_of_one_entry_at_proc_in_the_mount_table() {
    let id = mounted(Path::new("/proc"))
        .expect("statx answers for /proc with a mount ID")
        .to_string();
    let table = std::fs::read("/proc/self/mountinfo").expect("the mount table is read");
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
    let error = mounted(&scratch.0.join("absent")).expect_err("a root that names no entry");
    assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
    assert!(error.to_string().contains("the mount of"), "{error}");
}

/// The worker thread confines the `statx` filter to one scan.
#[test]
fn a_scan_is_refused_where_statx_fails_for_its_root() {
    let scratch = Scratch::new("reach-hold-scan");
    let root = scratch.0.join("proc");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(root.join("self"))
        .expect("the root is made");
    let own = std::process::id();
    std::fs::write(root.join("self/status"), format!("NStgid:\t{own}\n"))
        .expect("the status is written");
    let id = mounted(&root).expect("statx answers for the root with a mount ID");
    let table = scratch.0.join("mountinfo");
    let tabled = |id: u64| {
        std::fs::write(&table, at_proc(id, 25, "proc", "rw") + "\n").expect("the table is written");
    };
    let scanning = (root.clone(), table.clone());
    let scan = move || {
        let (root, table) = &scanning;
        scanned(root, table, own, 7).map_err(|error| (error.kind(), error.to_string()))
    };
    tabled(id + 1);
    let (kind, text) = scan().expect_err("a table whose entry holds another mount ID");
    assert_eq!(kind, io::ErrorKind::InvalidData, "{text}");
    let reason = format!("no entry at /proc with the mount ID {id}");
    assert!(text.contains(&reason), "{text}");
    tabled(id);
    assert_eq!(scan(), Ok(false), "premise: the scan where statx answers");
    let (sent, taken) = mpsc::channel();
    thread::spawn(move || {
        crate::process_support::call_answered(libc::SYS_statx, libc::EPERM);
        let _ = sent.send(scan());
    });
    let answer = taken
        .recv_timeout(Duration::from_secs(10))
        .expect("the scan returns");
    let (kind, text) = answer.expect_err("a scan whose statx fails");
    assert_eq!(kind, io::ErrorKind::PermissionDenied, "{text}");
    assert!(text.contains("the mount of"), "{text}");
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
