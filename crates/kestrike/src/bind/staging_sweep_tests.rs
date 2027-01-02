//! Opening an owner lock triggers the staging sweep.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::held_directory::HeldDirectory;
use super::lock::{OWNER_RECORDS, OwnerLock};
use super::mappings::{KeptStaging, Mappings, swept};
use super::mappings_tests::{eni, replaced_once, sample};
use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
use crate::failover::assignment_tests::record;

const REFUSED: &str =
    "authority-refused-0000000000000000000000000000000000000000000000000000000000000000.tmp";
const HELD: &str =
    "authority-unconfirmed-1111111111111111111111111111111111111111111111111111111111111111.tmp";
const PROOF: &str = "bytes its record's proof refuses";
const KEPT: &str = "kept the staging entry \"mappings.tmp\": ";
const SPELLING: &str = "another spelling of a record's staging name";

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(
        &super::fixture::temp_base(),
        &format!("staging-{name}"),
        0o700,
    )
}

fn private(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

fn authority_bytes() -> Vec<u8> {
    record().encode().unwrap().to_vec()
}

fn mappings_bytes() -> Vec<u8> {
    let dir = scratch("encoded");
    sample(None).write(&dir.join("mappings")).unwrap();
    let bytes = fs::read(dir.join("mappings")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    bytes
}

fn format_5_bytes(record: &[u8], marks: &str) -> Vec<u8> {
    let text = std::str::from_utf8(record).unwrap();
    (replaced_once(text, "format=4\n", "format=5\n") + marks).into_bytes()
}

/// The encoder's bytes of a record with an ENI and one next hop. Under `edit` the one text of the record that
/// reads as its first word is replaced by its second, and no other byte differs: the record's proof refuses a
/// file that is whole otherwise.
fn eni_bytes(edit: Option<(&str, &str)>) -> Vec<u8> {
    let dir = scratch("encoded-eni");
    let mut owner = sample(None);
    owner.eni = Some(eni(1));
    owner.write(&dir.join("mappings")).unwrap();
    let text = fs::read_to_string(dir.join("mappings")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let Some((written, refused)) = edit else {
        return text.into_bytes();
    };
    replaced_once(&text, written, refused).into_bytes()
}

fn listed(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn reports(kept: &[KeptStaging]) -> Vec<String> {
    kept.iter().map(ToString::to_string).collect()
}

fn removed(name: &str, user: u32, bytes: usize) -> String {
    let held = match bytes {
        0 => "empty".to_owned(),
        _ => format!("{bytes} bytes that its record's proof accepts"),
    };
    format!("removed the staging entry {name:?}: a file of user {user} with one name, {held}")
}

/// `Foreign` marks an entry outside the owner's records. The sweep skips such entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swept {
    Removed,
    Kept(&'static str),
    Foreign,
}

type Plant = fn(&Path);

const ROWS: [(&str, Plant, Swept); 35] = [
    ("mappings.tmp", |at| private(at, b""), Swept::Removed),
    (
        "mappings.tmp",
        |at| private(at, b"format=3\ninstance=i-0123456789abcdef0\n"),
        Swept::Removed,
    ),
    (
        "mappings.tmp",
        |at| private(at, &mappings_bytes()),
        Swept::Removed,
    ),
    (
        "mappings.tmp",
        |at| private(at, &eni_bytes(None)),
        Swept::Removed,
    ),
    // The next hop's MAC with its group bit set, `0b` for `0a`.
    (
        "mappings.tmp",
        |at| {
            private(
                at,
                &eni_bytes(Some(("@0a:00:00:00:01:00", "@0b:00:00:00:01:00"))),
            )
        },
        Swept::Kept(PROOF),
    ),
    // The ENI's address outside the subnet the record holds, `10.0.1.0/24`.
    (
        "mappings.tmp",
        |at| {
            let edit = ("eni.ipv4=10.0.1.5\n", "eni.ipv4=10.0.2.5\n");
            private(at, &eni_bytes(Some(edit)))
        },
        Swept::Kept(PROOF),
    ),
    // The ENI's address inside its subnet, beside the one saved address, which is another.
    (
        "mappings.tmp",
        |at| {
            let edit = ("eni.ipv4=10.0.1.5\n", "eni.ipv4=10.0.1.6\n");
            private(at, &eni_bytes(Some(edit)))
        },
        Swept::Kept(PROOF),
    ),
    // The ENI's own MAC with its group bit set, `0b` for `0a`.
    (
        "mappings.tmp",
        |at| {
            let edit = ("eni.mac=0a:11:22:33:44:55\n", "eni.mac=0b:11:22:33:44:55\n");
            private(at, &eni_bytes(Some(edit)))
        },
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=4\ninstance=cut"),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=5\n"),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, &format_5_bytes(&mappings_bytes(), "nvme.mark=4711\n")),
        Swept::Removed,
    ),
    (
        "mappings.tmp",
        |at| private(at, &format_5_bytes(&mappings_bytes(), "")),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=6\n"),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=03\n"),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=0\n"),
        Swept::Kept(PROOF),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=3"),
        Swept::Kept(PROOF),
    ),
    (
        "authority.tmp",
        |at| super::fixture::make_socket(at),
        Swept::Kept("a socket"),
    ),
    (
        "mappings.tmp",
        |at| private(at, b"format=1\n"),
        Swept::Removed,
    ),
    (
        "mappings.tmp",
        |at| fs::hard_link(at.with_file_name("mappings"), at).unwrap(),
        Swept::Kept("a file of 2 names"),
    ),
    (
        "authority.tmp",
        |at| private(at, &authority_bytes()),
        Swept::Removed,
    ),
    (
        REFUSED,
        |at| private(at, &authority_bytes()),
        Swept::Kept(PROOF),
    ),
    (HELD, |at| private(at, b""), Swept::Removed),
    (
        "authority.tmp",
        |at| private(at, &authority_bytes()[..100]),
        Swept::Kept(PROOF),
    ),
    (
        "authority.tmp",
        |at| private(at, &[authority_bytes(), vec![0]].concat()),
        Swept::Kept("513 bytes, past its record's bound"),
    ),
    (
        "authority.tmp",
        |at| fs::create_dir(at).unwrap(),
        Swept::Kept("a directory"),
    ),
    (
        "authority.tmp",
        |at| std::os::unix::fs::symlink("mappings", at).unwrap(),
        Swept::Kept("a symbolic link"),
    ),
    (
        "authority.tmp",
        super::fixture::make_fifo,
        Swept::Kept("a FIFO"),
    ),
    ("mappings.TMP", |at| private(at, b""), Swept::Kept(SPELLING)),
    ("MAPPINGS.tmp", |at| private(at, b""), Swept::Kept(SPELLING)),
    (
        "Authority.tmp",
        |at| private(at, &authority_bytes()),
        Swept::Kept(SPELLING),
    ),
    (
        "authority-refused-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.tmp",
        |at| private(at, b""),
        Swept::Kept(SPELLING),
    ),
    (
        "authority.tmp.",
        |at| private(at, b""),
        Swept::Kept(SPELLING),
    ),
    ("host.key.tmp", |at| private(at, b""), Swept::Foreign),
    ("cell-owner.tmp", |at| private(at, b""), Swept::Foreign),
    (
        "authority-refused-0.tmp",
        |at| private(at, b""),
        Swept::Foreign,
    ),
];

#[test]
fn the_sweep_removes_an_empty_or_whole_staging_file_of_the_owner_and_keeps_and_names_every_other_entry()
 {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (name, plant, swept_as) in ROWS {
        let dir = scratch("row");
        sample(None).write(&dir.join("mappings")).unwrap();
        let record = fs::read(dir.join("mappings")).unwrap();
        plant(&dir.join(name));
        let planted = fs::symlink_metadata(dir.join(name)).unwrap().len();
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
        let reached = SCRIPT.take().unwrap().reached;
        let synced = reached.contains(&(RecordStep::DirectorySync, None));
        assert_eq!(synced, swept_as == Swept::Removed, "{name}: {reached:?}");
        seen.push((name, listed(&dir), reports(&kept)));
        assert_eq!(fs::read(dir.join("mappings")).unwrap(), record, "{name}");
        fs::remove_dir_all(&dir).unwrap();
        let (listing, report) = match swept_as {
            Swept::Removed => (
                vec!["mappings".to_owned()],
                vec![removed(name, owner, planted as usize)],
            ),
            Swept::Kept(cause) => (
                listed_with(name),
                vec![format!("kept the staging entry {name:?}: {cause}")],
            ),
            Swept::Foreign => (listed_with(name), vec![]),
        };
        expected.push((name, listing, report));
    }
    assert_eq!(
        seen, expected,
        "(the planted name, the directory's entries, the reports)"
    );
}

fn listed_with(name: &str) -> Vec<String> {
    let mut names = vec!["mappings".to_owned(), name.to_owned()];
    names.sort();
    names
}

#[test]
fn the_sweep_removes_a_digest_named_stage_only_under_the_name_its_record_derives() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let (binding, incarnation) = (
        record().binding().clone(),
        record().pair().key.incarnation(),
    );
    let refusal = format!(
        "{}.tmp",
        super::authority::refusal_name(&binding, incarnation)
    );
    let hold = format!(
        "{}.tmp",
        super::authority::unconfirmed_name(&binding, incarnation)
    );
    let dir = scratch("digest-named");
    for name in [&refusal, &hold, &REFUSED.to_owned(), &HELD.to_owned()] {
        private(&dir.join(name), &authority_bytes());
    }
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
    let names = listed(&dir);
    let left = [REFUSED, HELD].map(|name| fs::read(dir.join(name)).unwrap());
    fs::remove_dir_all(&dir).unwrap();
    let mut reported = reports(&kept);
    reported.sort();
    let mut expected = [REFUSED, HELD]
        .map(|name| format!("kept the staging entry {name:?}: {PROOF}"))
        .to_vec();
    expected.extend([&refusal, &hold].map(|name| removed(name, owner, authority_bytes().len())));
    expected.sort();
    assert_eq!(reported, expected);
    let mut stood = vec![REFUSED.to_owned(), HELD.to_owned()];
    stood.sort();
    assert_eq!(names, stood);
    assert_eq!(left, [authority_bytes(), authority_bytes()]);
}

#[test]
fn the_sweep_keeps_and_names_a_whole_staging_file_of_another_user_than_the_owner() {
    let user = fs::metadata("/proc/self").unwrap().uid();
    let other = user.checked_add(1).unwrap();
    let dir = scratch("another-user");
    private(&dir.join("authority.tmp"), &authority_bytes());
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), other, &OWNER_RECORDS);
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(names, ["authority.tmp"]);
    assert_eq!(
        reports(&kept),
        [format!(
            "kept the staging entry \"authority.tmp\": a file of user {user}"
        )]
    );
}

#[test]
fn the_sweep_keeps_and_names_a_device_node_of_the_owner_at_a_staging_name() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let dir = scratch("device-node");
    let node = dir.join("authority.tmp");
    let name = std::ffi::CString::new(node.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    let made = unsafe { libc::mknod(name.as_ptr(), libc::S_IFCHR | 0o600, libc::makedev(0, 0)) };
    if made != 0 {
        let refused = std::io::Error::last_os_error();
        fs::remove_dir_all(&dir).unwrap();
        assert!(
            matches!(refused.raw_os_error(), Some(libc::EPERM | libc::EACCES)),
            "the node's creation failed otherwise than for the caller's privilege: {refused}"
        );
        return super::fixture::not_run(&format!(
            "the directory takes no character device node 0:0 from this user: {refused}"
        ));
    }
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
    let stands = fs::symlink_metadata(&node).map(|meta| meta.file_type().is_char_device());
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        reports(&kept),
        ["kept the staging entry \"authority.tmp\": a special file"]
    );
    assert_eq!(stands.ok(), Some(true), "the node stands");
}

#[test]
fn the_owner_sweep_s_user_is_the_one_filesystem_uid_of_a_status_s_uid_line() {
    use super::mappings::filesystem_uid;
    let rows = [
        ("Uid:\t1000\t1001\t1002\t1003\n", Some(1003)),
        ("Uid:\t0\t0\t0\t4294967295\n", Some(u32::MAX)),
        ("Uid:\t1000\t1001\t1002\n", None),
        ("Uid:\t1000\t1001\t1002\t1003\t1004\n", None),
        ("Uid:\t1000\t1001\t1002\t01003\n", None),
        ("Uid:\t1000\t1001\t1002\t-1\n", None),
        ("Uid:\t1000\t1001\t1002\t4294967296\n", None),
        ("Uid:\t1000\tx\t1002\t1003\n", None),
        ("Uid:\t1\t1\t1\t1\nUid:\t2\t2\t2\t2\n", None),
        ("", None),
    ];
    let seen = rows.map(|(uid, _)| {
        let status = format!("Name:\tkestrike\nUmask:\t0022\n{uid}Gid:\t7\t7\t7\t8\n");
        (uid, filesystem_uid(status.as_bytes()))
    });
    assert_eq!(seen, rows, "(the status's Uid lines, the filesystem UID)");
    let named = b"Name:\t\xff\xfe-worker\nUid:\t1000\t1001\t1002\t1003\nGid:\t7\t7\t7\t8\n";
    assert_eq!(
        filesystem_uid(named),
        Some(1003),
        "a name that is no UTF-8 beside a whole Uid line"
    );
    let own = fs::read("/proc/thread-self/status").unwrap();
    assert_eq!(
        filesystem_uid(&own),
        Some(fs::metadata("/proc/thread-self").unwrap().uid()),
        "this thread set no filesystem UID of its own, so it reads as the thread's effective UID"
    );
}

#[test]
fn the_owner_sweep_holds_a_staging_file_to_the_filesystem_uid_of_its_status_and_removes_none_where_that_read_fails()
 {
    use super::mappings::{STAND_IN_STATUS, filesystem_user_at, sweep};
    use std::io::ErrorKind::{InvalidData, NotFound};
    enum Status {
        Holding(Vec<u8>),
        Absent,
        Directory,
        Fifo,
    }
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let other = user.checked_add(1).unwrap();
    let uid = |[real, effective, saved, filesystem]: [u32; 4]| {
        format!("Uid:\t{real}\t{effective}\t{saved}\t{filesystem}\n").into_bytes()
    };
    let own = uid([other, other, other, user]);
    let long = |bytes: usize| {
        let name = vec![b'n'; bytes - own.len() - b"Name:\t\n".len()];
        [b"Name:\t", &name[..], b"\n", &own[..]].concat()
    };
    let bound = usize::try_from(super::host::STATUS_BYTES).unwrap();
    assert_eq!(
        (long(bound).len(), long(bound + 1).len()),
        (bound, bound + 1)
    );
    let rows = [
        (
            "the filesystem UID alone is the file's user",
            Status::Holding(own.clone()),
            Ok(user),
        ),
        (
            "the filesystem UID alone is another user",
            Status::Holding(uid([user, user, user, other])),
            Ok(other),
        ),
        (
            "a status of the bound's length",
            Status::Holding(long(bound)),
            Ok(user),
        ),
        (
            "a status one byte past the bound",
            Status::Holding(long(bound + 1)),
            Err(InvalidData),
        ),
        (
            "a Uid line of three numbers",
            Status::Holding(format!("Uid:\t{user}\t{user}\t{user}\n").into_bytes()),
            Err(InvalidData),
        ),
        (
            "two Uid lines",
            Status::Holding([&own[..], &own[..]].concat()),
            Err(InvalidData),
        ),
        ("no status", Status::Absent, Err(NotFound)),
        ("a directory", Status::Directory, Err(InvalidData)),
        ("a FIFO", Status::Fifo, Err(InvalidData)),
    ];
    for (name, status, read) in rows {
        let (dir, aside) = (scratch("status-stage"), scratch("status"));
        let at = aside.join("status");
        match status {
            Status::Holding(bytes) => private(&at, &bytes),
            Status::Absent => {}
            Status::Directory => fs::create_dir(&at).unwrap(),
            Status::Fifo => super::fixture::make_fifo(&at),
        }
        private(&dir.join("mappings.tmp"), b"");
        STAND_IN_STATUS.set(Some(at.clone()));
        let kept = reports(&sweep(&HeldDirectory::open(&dir).unwrap(), &OWNER_RECORDS));
        STAND_IN_STATUS.set(None);
        let seen = filesystem_user_at(&at).map_err(|error| error.kind());
        let names = listed(&dir);
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&aside).unwrap();
        assert_eq!(seen, read, "{name}");
        let stands = vec!["mappings.tmp".to_owned()];
        match read {
            Ok(owner) if owner == user => {
                let gone = vec![removed("mappings.tmp", user, 0)];
                assert_eq!((kept, names), (gone, vec![]), "{name}");
            }
            Ok(_) => {
                let another =
                    format!("kept the staging entry \"mappings.tmp\": a file of user {user}");
                assert_eq!((kept, names), (vec![another], stands), "{name}");
            }
            Err(_) => {
                let unread = format!("the staging sweep read no owner: {}", at.display());
                assert!(
                    matches!(&kept[..], [line] if line.starts_with(&unread)),
                    "{name}: {kept:?}"
                );
                assert_eq!(names, stands, "{name}");
            }
        }
    }
}

#[test]
fn the_owner_sweep_reads_its_user_on_a_thread_whose_name_is_no_utf_8() {
    std::thread::spawn(|| {
        let name = b"\xff\xfe-worker\0";
        // SAFETY: `PR_SET_NAME` reads a NUL-terminated name of at most 16 bytes through the pointer, which refers
        // to a live array, and names the calling thread alone.
        let named = unsafe { libc::prctl(libc::PR_SET_NAME, name.as_ptr()) };
        assert_eq!(named, 0, "{}", std::io::Error::last_os_error());
        let status = fs::read("/proc/thread-self/status").unwrap();
        assert!(
            status.starts_with(b"Name:\t\xff\xfe-worker\n"),
            "the status holds the name's bytes"
        );
        let dir = scratch("named-thread");
        private(&dir.join("mappings.tmp"), b"");
        let held = HeldDirectory::open(&dir).unwrap();
        let kept = reports(&super::mappings::sweep(&held, &OWNER_RECORDS));
        let names = listed(&dir);
        fs::remove_dir_all(&dir).unwrap();
        let user = fs::metadata("/proc/thread-self").unwrap().uid();
        assert_eq!(kept, [removed("mappings.tmp", user, 0)]);
        assert_eq!(names, Vec::<String>::new(), "the sweep removed the file");
    })
    .join()
    .unwrap();
}

#[test]
fn a_sweep_whose_listing_fails_reports_it_and_removes_nothing() {
    if super::fixture::euid() == 0 {
        return super::fixture::not_run("root reads a directory whatever its mode");
    }
    let dir = scratch("unlisted");
    private(&dir.join("mappings.tmp"), b"");
    let held = HeldDirectory::open(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o300)).unwrap();
    let kept = swept(&held, 0, &OWNER_RECORDS);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(names, ["mappings.tmp"]);
    let report = reports(&kept);
    assert!(
        matches!(&report[..], [line] if line.starts_with("the staging sweep listed no entry: ")),
        "{report:?}"
    );
    assert_eq!(kept[0].entry(), None);
}

#[test]
fn the_sweep_s_allocations_do_not_grow_with_the_plain_entries_of_its_directory() {
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let measured = |count: usize| {
        let dir = scratch(&format!("plain-{count}"));
        for at in 0..count {
            private(&dir.join(format!("plain-{at:05}")), b"");
        }
        private(&dir.join("mappings.tmp"), b"");
        let held = HeldDirectory::open(&dir).unwrap();
        let before = crate::instrument::allocations();
        let kept = swept(&held, user, &OWNER_RECORDS);
        let allocations = crate::instrument::allocations() - before;
        let names = listed(&dir).len();
        drop(held);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            reports(&kept),
            [removed("mappings.tmp", user, 0)],
            "{count}"
        );
        assert_eq!(
            names, count,
            "{count}: the sweep removed the empty staging file"
        );
        allocations
    };
    let (few, many) = (measured(10), measured(2_000));
    assert_eq!(
        many, few,
        "allocations over 2,000 plain entries and over 10"
    );
}

#[test]
fn a_failed_unlink_keeps_its_staging_file_and_a_failed_sync_is_reported_behind_the_removal() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let rows = [
        (
            RecordStep::Unlink,
            vec!["mappings.tmp"],
            vec![],
            "kept the staging entry \"mappings.tmp\": its unlink failed",
        ),
        (
            RecordStep::DirectorySync,
            vec![],
            vec![removed("mappings.tmp", owner, 0)],
            "the directory sync behind the staging sweep's unlinks failed",
        ),
    ];
    for (step, left, gone, report) in rows {
        let dir = scratch("failed-step");
        private(&dir.join("mappings.tmp"), b"");
        SCRIPT.set(Some(Script {
            outcomes: vec![(step, Scripted::Errno(libc::EIO))],
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
        let reached = SCRIPT.take().unwrap().reached;
        let names = listed(&dir);
        fs::remove_dir_all(&dir).unwrap();
        let failed = (step, Some(Scripted::Errno(libc::EIO)));
        assert!(reached.contains(&failed), "{reached:?}");
        assert_eq!(names, left, "{step:?}");
        let reported = reports(&kept);
        let (failed, removals) = reported.split_last().unwrap();
        assert_eq!(removals, gone, "{step:?}: the removals reported");
        assert!(failed.starts_with(report), "{step:?}: {reported:?}");
    }
}

#[test]
fn the_owner_lock_removes_a_whole_and_an_empty_staging_file_and_the_next_writes_succeed() {
    let _live = super::fixture::Live::enter();
    let dir = scratch("crashed");
    private(&dir.join("mappings.tmp"), &mappings_bytes());
    private(&dir.join("authority.tmp"), b"");
    let mut lock = OwnerLock::acquire(&dir).unwrap();
    let (kept, swept_names) = (reports(&lock.take_kept()), listed(&dir));
    sample(None)
        .write_in(lock.directory(), "mappings".as_ref())
        .unwrap();
    let authority = authority_bytes();
    Mappings::write_bytes_in(lock.directory(), "authority".as_ref(), &authority).unwrap();
    let written = (listed(&dir), fs::read(dir.join("authority")).unwrap());
    drop(lock);
    fs::remove_dir_all(&dir).unwrap();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let mut gone = [
        removed("mappings.tmp", user, mappings_bytes().len()),
        removed("authority.tmp", user, 0),
    ];
    gone.sort();
    let mut kept = kept;
    kept.sort();
    assert_eq!(kept, gone);
    assert_eq!(swept_names, ["bind.lock"]);
    assert_eq!(
        written,
        (
            ["authority", "bind.lock", "mappings"]
                .map(str::to_owned)
                .to_vec(),
            authority
        )
    );
}

fn volume_bytes(volume: &str, boot: u8) -> Vec<u8> {
    let dir = scratch("encoded-volume");
    let mut record = sample(None);
    record.boot = format!("6f2a9a1c-0000-4000-8000-00000000000{boot}");
    let nvme = record.nvme.as_mut().unwrap();
    nvme.volume = format!("vol-{volume}");
    nvme.serial = format!("vol{volume}");
    record.write(&dir.join("mappings")).unwrap();
    let bytes = fs::read(dir.join("mappings")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    bytes
}

#[test]
fn the_owner_lock_keeps_and_names_a_whole_staged_record_of_another_volume_than_the_record_beside_it()
 {
    let _live = super::fixture::Live::enter();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let (own, later, other) = (
        volume_bytes("0123456789abcdef0", 1),
        volume_bytes("0123456789abcdef0", 2),
        volume_bytes("0fedcba9876543210", 1),
    );
    assert_ne!(own, later, "premise: the two records of one volume differ");
    let unread = b"format=4\ninstance=cut".to_vec();
    let rows = [
        ("the directory's volume", Some(&own), &later, true),
        ("another volume", Some(&own), &other, false),
        ("no record beside it", None, &other, true),
        (
            "a record beside it that does not parse",
            Some(&unread),
            &other,
            false,
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (case, beside, staged, gone) in rows {
        let dir = scratch("other-volume");
        if let Some(beside) = beside {
            private(&dir.join("mappings"), beside);
        }
        private(&dir.join("mappings.tmp"), staged);
        let mut lock = OwnerLock::acquire(&dir).unwrap();
        let report = reports(&lock.take_kept());
        let left = fs::read(dir.join("mappings.tmp")).ok();
        drop(lock);
        fs::remove_dir_all(&dir).unwrap();
        let line = match (case, gone) {
            (_, true) => removed("mappings.tmp", user, staged.len()),
            ("another volume", false) => {
                format!("{KEPT}a whole record of another volume than the record beside it")
            }
            _ => format!("{KEPT}its read failed: the record beside it does not read: Format("),
        };
        let stated = matches!(&report[..], [only] if only.starts_with(&line) && (gone == only.starts_with("removed ")));
        let whole = case == "a record beside it that does not parse" || report == [line];
        seen.push((case, stated && whole, left));
        expected.push((case, true, (!gone).then(|| staged.clone())));
    }
    assert_eq!(
        seen, expected,
        "(the case, the one report line reads as stated, the staged bytes that stand)"
    );
}

/// OWN-VOLUME beside a record that an ended removal set aside. A record at the removal's own name,
/// `mappings.removing`, beside no entry at `mappings`, is the witness of a staged record as it is at its own
/// name: the acquisition moves it back ahead of its sweep. So a whole staged record of another volume is kept and
/// named, and one of the directory's volume is removed, each as beside the same record at `mappings`, and the
/// record stands at `mappings` behind the acquisition.
///
/// A sweep that runs ahead of the move back finds no witness and removes the staged record of the other volume.
#[test]
fn the_owner_lock_holds_a_staged_record_against_a_record_that_an_ended_removal_set_aside() {
    let _live = super::fixture::Live::enter();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let (own, later, other) = (
        volume_bytes("0123456789abcdef0", 1),
        volume_bytes("0123456789abcdef0", 2),
        volume_bytes("0fedcba9876543210", 1),
    );
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
    let rows = [
        ("the directory's volume", &later, true),
        ("another volume", &other, false),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (case, staged, gone) in rows {
        let dir = scratch("set-aside-volume");
        private(&dir.join("mappings.removing"), &own);
        private(&dir.join("mappings.tmp"), staged);
        let mut lock = OwnerLock::acquire(&dir).unwrap();
        let report = reports(&lock.take_kept());
        let record = match fs::read(dir.join("mappings")) {
            Ok(bytes) => Some(bytes == own),
            Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => None,
            Err(unread) => panic!("{case}: {unread}"),
        };
        let stands = listed(&dir);
        let staging = fs::read(dir.join("mappings.tmp")).ok();
        let staging = staging.map(|bytes| &bytes == staged);
        drop(lock);
        fs::remove_dir_all(&dir).unwrap();
        seen.push((case, report, record, stands, staging));
        let (line, left) = match gone {
            true => (
                removed("mappings.tmp", user, staged.len()),
                names(&["bind.lock", "mappings"]),
            ),
            false => (
                format!("{KEPT}a whole record of another volume than the record beside it"),
                names(&["bind.lock", "mappings", "mappings.tmp"]),
            ),
        };
        expected.push((case, vec![line], Some(true), left, (!gone).then_some(true)));
    }
    assert_eq!(
        seen, expected,
        "(the case, the sweep's report, whether `mappings` holds the record, the directory's names, whether \
         `mappings.tmp` holds the bytes that were staged)"
    );
}

fn client_bytes(id: &str, boot: u8) -> Vec<u8> {
    let dir = scratch("encoded-client");
    let mut record = sample(None);
    record.boot = format!("6f2a9a1c-0000-4000-8000-00000000000{boot}");
    record.nvme = None;
    let mut bound = eni(1);
    bound.eni.id = id.to_owned();
    record.eni = Some(bound);
    record.write(&dir.join("mappings")).unwrap();
    let bytes = fs::read(dir.join("mappings")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    bytes
}

fn unnamed(record: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(record).unwrap();
    replaced_once(
        text,
        "nvme.volume=vol-0123456789abcdef0\n",
        "nvme.volume=\n",
    )
    .into_bytes()
}

const WITNESS: &str = "its read failed: the record beside it is no witness: ";
const MIXED: &str =
    "a whole record with a volume beside a record with none, or with none beside a record with one";

#[test]
fn the_owner_lock_keeps_a_whole_staged_record_that_no_admitted_record_beside_it_shows_to_be_its_own()
 {
    let _live = super::fixture::Live::enter();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let (own, later) = (
        volume_bytes("0123456789abcdef0", 1),
        volume_bytes("0123456789abcdef0", 2),
    );
    let (client, client_later, other_client) = (
        client_bytes("eni-0123456789abcdef0", 1),
        client_bytes("eni-0123456789abcdef0", 2),
        client_bytes("eni-0fedcba9876543210", 2),
    );
    let (blank, blank_later) = (unnamed(&own), unnamed(&later));
    let idless = |record: &[u8]| {
        let text = std::str::from_utf8(record).unwrap();
        replaced_once(text, "eni.id=eni-0123456789abcdef0\n", "eni.id=\n").into_bytes()
    };
    let (anonymous, anonymous_later) = (idless(&client), idless(&client_later));
    for parsed in [&blank, &blank_later] {
        let text = std::str::from_utf8(parsed).unwrap();
        let volume = Mappings::parsed(text).map(|record| record.nvme.map(|nvme| nvme.volume));
        assert_eq!(
            volume.ok(),
            Some(Some(String::new())),
            "premise: a record with an empty volume parses"
        );
    }
    let held = |mode: u32| {
        format!(
            "{KEPT}{WITNESS}it is user {user}'s, with mode {mode:04o}, where user {user} or root is to own it \
             and no other user is to write it"
        )
    };
    let rows = [
        ("the directory's volume", &own, 0o600, &later, None),
        (
            "the directory's volume in two records of format 5",
            &format_5_bytes(&own, "nvme.mark=4711\n"),
            0o600,
            &format_5_bytes(&later, "nvme.mark=4711\n"),
            None,
        ),
        (
            "a record beside it that its group can write",
            &own,
            0o620,
            &later,
            Some(held(0o620)),
        ),
        (
            "a record beside it that others can write",
            &own,
            0o602,
            &later,
            Some(held(0o602)),
        ),
        (
            "two records of one text that is no volume ID",
            &blank,
            0o600,
            &blank_later,
            Some(format!("{KEPT}{WITNESS}it names no volume ID: \"\"")),
        ),
        (
            "two records of no volume and one text that is no ENI ID",
            &anonymous,
            0o600,
            &anonymous_later,
            Some(format!("{KEPT}{WITNESS}it names no ENI ID: \"\"")),
        ),
        (
            "two records of one ENI and no volume",
            &client,
            0o600,
            &client_later,
            None,
        ),
        (
            "two records of no volume and two ENIs",
            &client,
            0o600,
            &other_client,
            Some(format!(
                "{KEPT}a whole record of another ENI than the record beside it"
            )),
        ),
        (
            "a record of a volume beside a record of an ENI alone",
            &client,
            0o600,
            &later,
            Some(format!("{KEPT}{MIXED}")),
        ),
        (
            "a record of an ENI alone beside a record of a volume",
            &own,
            0o600,
            &client_later,
            Some(format!("{KEPT}{MIXED}")),
        ),
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (case, beside, mode, staged, kept) in rows {
        let dir = scratch("witness");
        private(&dir.join("mappings"), beside);
        fs::set_permissions(dir.join("mappings"), fs::Permissions::from_mode(mode)).unwrap();
        private(&dir.join("mappings.tmp"), staged);
        let mut lock = OwnerLock::acquire(&dir).unwrap();
        let report = reports(&lock.take_kept());
        let left = fs::read(dir.join("mappings.tmp")).ok();
        drop(lock);
        fs::remove_dir_all(&dir).unwrap();
        let stands = left.map(|left| left == *staged);
        seen.push((case, report, stands));
        let line = kept.clone();
        let line = line.unwrap_or_else(|| removed("mappings.tmp", user, staged.len()));
        expected.push((case, vec![line], kept.map(|_| true)));
    }
    assert_eq!(
        seen, expected,
        "(the case, the report, whether the stage stands with its bytes)"
    );
}

#[test]
fn the_volume_proof_takes_no_witness_whose_mount_does_not_read_or_that_another_user_owns() {
    let _live = super::fixture::Live::enter();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let (own, later) = (
        volume_bytes("0123456789abcdef0", 1),
        volume_bytes("0123456789abcdef0", 2),
    );
    let dir = scratch("witness-place");
    private(&dir.join("mappings"), &own);
    private(&dir.join("mappings.tmp"), &later);
    let held = HeldDirectory::open(&dir).unwrap();
    let faulted = |_: &[u8], staged: &fs::File| {
        super::held_directory::UNREAD.set(Some(libc::EIO));
        Mappings::staged_beside(&held, user, staged)
    };
    let [mappings, _] = OWNER_RECORDS;
    let family = super::mappings::Family {
        whole: &faulted,
        ..mappings
    };
    let unread = swept(&held, user, &[family]);
    let took = super::held_directory::UNREAD.take().is_none();
    assert!(took, "the proof's read of the witness took the fault");
    let unread = (
        reports(&unread),
        unread
            .iter()
            .map(KeptStaging::misplaced)
            .collect::<Vec<_>>(),
        fs::read(dir.join("mappings.tmp")).ok() == Some(later),
    );
    let proof = |owner: u32| {
        let staged = fs::File::open(dir.join("mappings.tmp")).unwrap();
        Mappings::staged_beside(&held, owner, &staged).map_err(|error| error.to_string())
    };
    let other = user.checked_add(1).unwrap();
    let (by_owner, by_other) = (proof(user), proof(other));
    drop(held);
    fs::remove_dir_all(&dir).unwrap();
    let error = std::io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        unread,
        (
            vec![format!(
                "{KEPT}its read failed: the mount of the file mappings or of its directory could not be read: \
                 {error}"
            )],
            vec![true],
            true
        ),
        "(the report, each line's misplaced answer, whether the stage stands with its bytes)"
    );
    assert_eq!(by_owner, Ok(true));
    let refused = format!(
        "the record beside it is no witness: it is user {user}'s, with mode 0600, where user {other} or \
         root is to own it and no other user is to write it"
    );
    match user {
        0 => assert_eq!(by_other, Ok(true)),
        _ => assert_eq!(by_other, Err(refused)),
    }
}

#[test]
fn an_acquire_the_lock_s_holder_refuses_leaves_the_staging_files_as_they_stand() {
    let _live = super::fixture::Live::enter();
    let dir = scratch("held");
    let holder = OwnerLock::acquire(&dir).unwrap();
    private(&dir.join("mappings.tmp"), b"");
    let refused = OwnerLock::acquire(&dir)
        .map(drop)
        .map_err(|error| error.kind());
    let names = listed(&dir);
    drop(holder);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(refused, Err(std::io::ErrorKind::WouldBlock));
    assert_eq!(names, ["bind.lock", "mappings.tmp"]);
}

/// A file takes its owner from the creating thread's filesystem UID, which can differ from the owner UID of
/// `/proc/self`.
#[test]
fn the_owner_lock_s_sweep_removes_a_staging_file_of_the_calling_thread_s_user_where_the_leader_s_differs()
 {
    use std::os::fd::AsFd;
    let _live = super::fixture::Live::enter();
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let other = user.checked_add(1).unwrap();
    let dir = scratch("thread-user");
    private(&dir.join("mappings.tmp"), &mappings_bytes());
    super::mappings::PROCFS_USER.set(Some(("/proc/self", other)));
    let acquired = OwnerLock::acquire(&dir).map(|mut lock| reports(&lock.take_kept()));
    let swept_names = listed(&dir);
    private(&dir.join("authority.tmp"), &authority_bytes());
    let opened = fs::File::open(&dir).unwrap();
    let at_leader = reports(&super::mappings::sweep_at(opened.as_fd(), &OWNER_RECORDS));
    private(&dir.join("mappings.tmp"), &mappings_bytes());
    super::mappings::PROCFS_USER.set(Some(("/proc/thread-self", other)));
    let at_thread =
        super::fixture::acquired_once_free(&dir).map(|mut lock| reports(&lock.take_kept()));
    super::mappings::PROCFS_USER.set(None);
    let kept = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        acquired.unwrap(),
        [removed("mappings.tmp", user, mappings_bytes().len())]
    );
    assert_eq!(swept_names, ["bind.lock"]);
    let kept_of = |name: &str| format!("kept the staging entry {name:?}: a file of user {user}");
    assert_eq!(
        at_leader,
        [kept_of("authority.tmp")],
        "`sweep_at` holds a staging file to the leader's user"
    );
    let mut at_thread = at_thread.unwrap();
    at_thread.sort();
    assert_eq!(
        at_thread,
        [kept_of("authority.tmp"), kept_of("mappings.tmp")],
        "the owner lock's sweep holds a staging file to the calling thread's user"
    );
    assert_eq!(kept, ["authority.tmp", "bind.lock", "mappings.tmp"]);
}

/// The kernel reports every user that the caller's user namespace leaves unmapped as the overflow UID, so a writer
/// whose own UID reads as that value cannot tell its staging file from another user's: both sweeps keep the file.
#[test]
fn both_sweeps_keep_a_staging_file_of_the_overflow_uid_where_the_writer_s_uid_reads_as_it() {
    use std::os::fd::AsFd;
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let dir = scratch("overflow-user");
    let config = scratch("overflow-file");
    let overflow = super::fixture::StandInOverflow::holding(&config, &format!("{user}\n"));
    private(&dir.join("mappings.tmp"), b"");
    let held = HeldDirectory::open(&dir).unwrap();
    let at_thread = reports(&super::mappings::sweep(&held, &OWNER_RECORDS));
    let opened = fs::File::open(&dir).unwrap();
    let at_leader = reports(&super::mappings::sweep_at(opened.as_fd(), &OWNER_RECORDS));
    let (names, bytes) = (listed(&dir), fs::read(dir.join("mappings.tmp")).unwrap());
    drop(overflow);
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&config).unwrap();
    let kept = format!("kept the staging entry \"mappings.tmp\": a file of user {user}");
    assert_eq!((at_thread, at_leader), (vec![kept.clone()], vec![kept]));
    assert_eq!((names, bytes), (vec!["mappings.tmp".to_owned()], vec![]));
}

#[test]
fn a_sweep_whose_overflow_read_fails_keeps_every_candidate_and_a_sweep_with_none_reads_no_overflow()
{
    let user = fs::metadata("/proc/thread-self").unwrap().uid();
    let dir = scratch("overflow-unread");
    let overflow = super::fixture::StandInOverflow::reading(&dir.join("absent"));
    let empty = reports(&swept(
        &HeldDirectory::open(&dir).unwrap(),
        user,
        &OWNER_RECORDS,
    ));
    private(&dir.join("mappings.tmp"), b"");
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), user, &OWNER_RECORDS);
    drop(overflow);
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(empty, Vec::<String>::new());
    let report = reports(&kept);
    assert!(
        matches!(&report[..], [line] if line.starts_with("the staging sweep read no owner: ")),
        "{report:?}"
    );
    assert_eq!(names, ["mappings.tmp"]);
}

#[test]
fn an_acquire_its_lock_check_refuses_leaves_the_staging_files_as_they_stand() {
    let _live = super::fixture::Live::enter();
    let dir = scratch("unchecked");
    drop(OwnerLock::acquire(&dir).unwrap());
    private(&dir.join("mappings.tmp"), b"");
    let (runs, kept) = (std::rc::Rc::default(), std::rc::Rc::default());
    super::lock_name_tests::replace_ahead_of_each_look(
        dir.join("bind.lock"),
        std::rc::Rc::clone(&runs),
        std::rc::Rc::clone(&kept),
    );
    let refused = super::fixture::acquired_once_free(&dir).map(drop);
    kept.borrow_mut().clear();
    let named = refused
        .as_ref()
        .err()
        .and_then(super::lock::LockNameRefusal::of);
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        (runs.get(), named),
        (4, Some(super::lock::LockNameRefusal { tries: 4 })),
        "(replacements of the lock entry, the refusal)"
    );
    assert_eq!(names, ["bind.lock", "mappings.tmp"]);
}

#[test]
fn an_acquire_the_directory_s_lock_refuses_leaves_the_staging_files_as_they_stand() {
    let _live = super::fixture::Live::enter();
    let dir = scratch("unchecked-directory");
    drop(OwnerLock::acquire(&dir).unwrap());
    private(&dir.join("mappings.tmp"), b"");
    let reader = fs::File::open(&dir).unwrap();
    let alone = super::lock::alone_on(&reader, super::lock::DIRECTORY_BYTE).ok();
    let refused = OwnerLock::acquire(&dir)
        .map(drop)
        .map_err(|error| error.kind());
    drop(reader);
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        alone,
        Some(true),
        "premise: the reader holds the byte alone"
    );
    assert_eq!(refused, Err(std::io::ErrorKind::WouldBlock));
    assert_eq!(names, ["bind.lock", "mappings.tmp"]);
}

thread_local! {
    static TAKEN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// The proof renames another file of the owner over the staging name, as another process could between the
/// sweep's open and its unlink.
const TAKEN_BEHIND_THE_OPEN: super::mappings::Family<'static> = super::mappings::Family {
    names: &|name| name == b"record",
    bound: 64,
    whole: &|_, _| {
        TAKEN.with_borrow(|dir| {
            let dir = dir.as_ref().expect("the case's directory");
            private(&dir.join("other"), b"another file");
            fs::rename(dir.join("other"), dir.join("record.tmp")).map(|()| true)
        })
    },
};

const UNREAD: super::mappings::Family<'static> = super::mappings::Family {
    names: &|name| name == b"record",
    bound: 64,
    whole: &|_, _| Err(std::io::Error::from_raw_os_error(libc::EIO)),
};

#[test]
fn the_sweep_keeps_a_staging_file_whose_read_fails_and_reports_the_failed_read() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let dir = scratch("unread");
    private(&dir.join("record.tmp"), b"a whole record");
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &[UNREAD]);
    let reached = SCRIPT.take().unwrap().reached;
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        reports(&kept),
        ["kept the staging entry \"record.tmp\": its read failed: Input/output error (os error 5)"]
    );
    assert_eq!(names, ["record.tmp"]);
    assert_eq!(reached, [], "no unlink and no directory sync");
}

#[test]
fn the_sweep_keeps_a_staging_name_that_another_file_took_behind_its_open() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let dir = scratch("taken");
    private(&dir.join("record.tmp"), b"a whole record");
    TAKEN.set(Some(dir.clone()));
    let kept = swept(
        &HeldDirectory::open(&dir).unwrap(),
        owner,
        &[TAKEN_BEHIND_THE_OPEN],
    );
    TAKEN.set(None);
    let left = fs::read(dir.join("record.tmp")).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        reports(&kept),
        ["kept the staging entry \"record.tmp\": its name links another file than the one opened"]
    );
    assert_eq!(left, b"another file");
}

#[test]
fn the_sweep_keeps_a_staging_file_whose_read_open_fails_and_reports_the_open() {
    if super::fixture::euid() == 0 {
        return super::fixture::not_run("root opens a file whatever its mode");
    }
    let owner = fs::metadata("/proc/thread-self").unwrap().uid();
    let dir = scratch("unopened");
    let at = dir.join("mappings.tmp");
    private(&at, &mappings_bytes());
    fs::set_permissions(&at, fs::Permissions::from_mode(0o000)).unwrap();
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
    let reached = SCRIPT.take().unwrap().reached;
    fs::set_permissions(&at, fs::Permissions::from_mode(0o600)).unwrap();
    let left = fs::read(&at).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        reports(&kept),
        [
            "kept the staging entry \"mappings.tmp\": its open failed: Permission denied (os error 13)"
        ]
    );
    assert_eq!(left, mappings_bytes());
    assert_eq!(reached, [], "no unlink and no directory sync");
}

/// A family of the record `record` whose proof accepts every file, so its sweep removes each whole file of
/// the owner that it takes for a staging entry of `record`.
const ACCEPTED: super::mappings::Family<'static> = super::mappings::Family {
    names: &|name| name == b"record",
    bound: 64,
    whole: &|_, _| Ok(true),
};

/// A record's displaced name is no staging name. A whole file of the owner with one link stands under each
/// spelling of `record.displaced` that the staging match would fold, behind a sweep of the record's family
/// whose proof accepts every file, through `sweep_at` and through `swept`: the sweep reports no entry and
/// makes one unlink, that of the same bytes under `record.tmp`, which it removes.
#[test]
fn the_sweep_leaves_a_whole_file_at_a_record_s_displaced_name_and_reports_nothing() {
    use std::os::fd::AsFd;
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let displaced = [
        "record.displaced",
        "record.DISPLACED",
        "record.displaced.",
        "record.dis\u{ad}placed",
    ];
    for sweep in ["sweep_at", "swept"] {
        let dir = scratch("displaced");
        for name in displaced {
            private(&dir.join(name), b"a whole record");
        }
        private(&dir.join("record.tmp"), b"a whole record");
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let kept = match sweep {
            "sweep_at" => {
                let opened = fs::File::open(&dir).unwrap();
                super::mappings::sweep_at(opened.as_fd(), &[ACCEPTED])
            }
            _ => swept(&HeldDirectory::open(&dir).unwrap(), owner, &[ACCEPTED]),
        };
        let reached = SCRIPT.take().unwrap().reached;
        let names = listed(&dir);
        let left = displaced.map(|name| fs::read(dir.join(name)).unwrap());
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            reports(&kept),
            [removed("record.tmp", owner, b"a whole record".len())],
            "{sweep}: the staging file's removal is the one line, and no displaced entry is reported"
        );
        let mut stands = displaced.to_vec();
        stands.sort_unstable();
        assert_eq!(names, stands, "{sweep}: the staging file alone is removed");
        assert_eq!(left, [b"a whole record"; 4], "{sweep}");
        let removal = [
            (RecordStep::Unlink, None),
            (RecordStep::DirectoryOpen, None),
            (RecordStep::DirectorySync, None),
        ];
        assert_eq!(reached, removal, "{sweep}: one unlink, the staging file's");
    }
}

/// The owner lock's `acquire` does nothing of its own at a record's displaced name. A whole mappings record
/// of the caller's user with one link stands under `mappings.displaced`, the name an exchanging write of
/// that record would leave a displaced entry under, in a directory that holds no staged entry. `acquire`
/// returns the lock with an empty sweep report, as it does in a directory that holds no such file. A watch
/// on the file, read ahead of the case's own read, shows that `acquire` opens it for no data. The file holds
/// its bytes, and its name links the file laid there, by a descriptor the case holds across `acquire`, with
/// its one name.
#[test]
fn the_owner_lock_s_acquire_leaves_a_whole_file_at_a_record_s_displaced_name_and_ends_as_without_it()
 {
    use super::fixture::{data_opened, laid};
    let _live = super::fixture::Live::enter();
    let whole = mappings_bytes();
    let [beside, plain] = ["displaced-acquire", "displaced-acquire-control"].map(scratch);
    let displaced = beside.join("mappings.displaced");
    private(&displaced, &whole);
    let held = fs::File::open(&displaced).unwrap();
    let acquired = |dir: &Path| {
        let kept = OwnerLock::acquire(dir).map(|mut lock| reports(&lock.take_kept()));
        (kept.map_err(|error| error.kind()), listed(dir))
    };
    let mut ended = None;
    let opened = data_opened(&displaced, || ended = Some(acquired(&beside)));
    let control = acquired(&plain);
    let left = (
        fs::read(&displaced).ok().map(|read| read == whole),
        laid(&displaced, &held),
    );
    let watched = left.0.is_some() && data_opened(&displaced, || drop(fs::read(&displaced)));
    for dir in [beside, plain] {
        fs::remove_dir_all(dir).unwrap();
    }
    let free = |names: &[&str]| {
        let names: Vec<String> = names.iter().map(ToString::to_string).collect();
        (Ok(Vec::<String>::new()), names)
    };
    assert_eq!(
        left,
        (Some(true), Some((true, 1))),
        "the displaced name's file: its bytes, and whether its name links the file laid there with its \
         one name"
    );
    assert_eq!(
        (ended, control),
        (
            Some(free(&["bind.lock", "mappings.displaced"])),
            free(&["bind.lock"])
        ),
        "(beside the file, without it): the sweep's report and the directory's names"
    );
    assert_eq!(
        (opened, watched),
        (false, true),
        "(whether `acquire` opened the displaced name's file for data, control: whether the watch reports \
         a read of the file)"
    );
}

#[test]
fn a_kept_and_a_removed_line_show_each_byte_of_their_directory_outside_printable_ascii_escaped() {
    use std::os::unix::ffi::OsStrExt;
    let _live = super::fixture::Live::enter();
    let dir = scratch("located");
    private(&dir.join("mappings.tmp"), b"no record");
    private(&dir.join("authority.tmp"), b"");
    let mut lock = OwnerLock::acquire(&dir).unwrap();
    let report = lock.take_kept();
    drop(lock);
    fs::remove_dir_all(&dir).unwrap();
    let named = Path::new(std::ffi::OsStr::from_bytes(
        b"/run/k\xc3\xa9b\xc2\xa0\xff \"s\\\n\x7f'",
    ));
    let mut lines: Vec<String> = report
        .iter()
        .map(|line| line.located(named, "act").to_string())
        .collect();
    lines.sort();
    let shown = r#" in /run/k\xc3\xa9b\xc2\xa0\xff \"s\\\n\x7f\': "#;
    let opens = [
        format!("kept the staging entry \"mappings.tmp\"{shown}"),
        format!("removed the staging entry \"authority.tmp\"{shown}"),
    ];
    let held: Vec<bool> = (lines.iter().zip(&opens))
        .map(|(line, open)| line.starts_with(open.as_str()))
        .collect();
    assert_eq!((lines.len(), held), (2, vec![true; 2]), "{lines:#?}");
}
thread_local! {
    static PROVED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const COUNTED: super::mappings::Family<'static> = super::mappings::Family {
    names: &|name| name == b"record",
    bound: 64,
    whole: &|_, _| {
        PROVED.set(PROVED.get() + 1);
        Ok(true)
    },
};

/// If the mount comparison fails, the sweep preserves the staging entry's bytes whether the entry is empty or
/// whole. The sweep marks the entry as misplaced, reports the mount-read error, and stops processing the entry
/// before the family's proof, unlink, or directory sync.
#[test]
fn the_sweep_keeps_a_staging_file_whose_mount_comparison_fails_ahead_of_its_proof_and_its_unlink() {
    let owner = fs::metadata("/proc/self").unwrap().uid();
    let unread = "kept the staging entry \"record.tmp\": its open failed: the mount of the file record.tmp or of \
                  its directory could not be read: Too many open files (os error 24)";
    for (case, bytes, proofs) in [("empty", &b""[..], 0), ("whole", &b"a whole record"[..], 1)] {
        let dir = scratch("unplaced");
        private(&dir.join("record.tmp"), bytes);
        let held = HeldDirectory::open(&dir).unwrap();
        let sweep = || {
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(|_| {}),
            }));
            PROVED.set(0);
            let kept = swept(&held, owner, &[COUNTED]);
            let reached = SCRIPT.take().unwrap().reached;
            let misplaced: Vec<bool> = kept.iter().map(KeptStaging::misplaced).collect();
            let left = fs::read(dir.join("record.tmp")).ok();
            (reports(&kept), misplaced, PROVED.get(), reached.len(), left)
        };
        super::UNREAD.set(Some(libc::EMFILE));
        let refused = sweep();
        let compared = super::UNREAD.take().is_none();
        let control = sweep();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            (refused, compared),
            (
                (
                    vec![unread.to_owned()],
                    vec![true],
                    0,
                    0,
                    Some(bytes.to_vec())
                ),
                true
            ),
            "{case}: ((the report, the entry reads as misplaced, the proof's calls, the steps reached, the \
             entry's bytes), the sweep's pin of the entry took the fault)"
        );
        assert_eq!(
            control,
            (
                vec![removed("record.tmp", owner, bytes.len())],
                vec![false],
                proofs,
                3,
                None
            ),
            "{case}: with the mount read, the sweep removes the entry and reports it: an unlink, the \
             directory's open and its sync"
        );
    }
}

/// The removal's own name of a record is its name with `.removing` behind it: the third reserved suffix. Each
/// writer, and the watermark log's constructor, refuses a name whose ASCII bytes end in it, by the match of the
/// staging suffix, with `InvalidInput` ahead of the first step and a text that holds the name and the suffix,
/// and the entry at the name stands as it stood. No such name is a staging name, so no sweep lists one. A name
/// that holds the suffix's letters short of its end is a record's name and is written.
///
/// A check that knows the staging and the displaced suffix alone writes a record under a removal's name.
#[test]
fn a_record_name_ending_in_the_removal_s_suffix_is_refused_ahead_of_every_step_and_is_no_staging_name()
 {
    use super::mappings::staged_record;
    use super::record_step::scripted_run;
    use crate::storage::store::FileLog;
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    type Writer = fn(&Path, &str) -> std::io::Result<()>;
    let writers: [(&str, Writer); 4] = [
        ("write", |dir, name| sample(None).write(&dir.join(name))),
        ("write_kept", |dir, name| {
            Mappings::write_kept(&dir.join(name), b"written").map(drop)
        }),
        ("write_bytes_in", |dir, name| {
            let held = HeldDirectory::open(dir)?;
            Mappings::write_bytes_in(&held, OsStr::new(name), b"written")
        }),
        ("FileLog::new", |dir, name| {
            FileLog::new(dir.join(name)).map(drop)
        }),
    ];
    let reserved = [
        "mappings.removing",
        "backup.REMOVING",
        "backup.tmp.removing",
        ".removing",
        "backup.remo\u{ad}ving",
        "backup.removing..",
    ];
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (writer, write) in writers {
        for name in reserved {
            let dir = scratch("removing-name");
            let entry = dir.join(name);
            fs::write(&entry, b"kept").unwrap();
            let inode = fs::symlink_metadata(&entry).unwrap().ino();
            let (written, reached) = scripted_run(&[], |_| {}, || write(&dir, name));
            let after = (
                fs::read_to_string(&entry).ok(),
                fs::symlink_metadata(&entry).ok().map(|meta| meta.ino()),
            );
            fs::remove_dir_all(&dir).unwrap();
            let named = written.as_ref().err().is_some_and(|error| {
                let text = error.to_string();
                text.contains(&format!("{name:?}")) && text.contains("\".removing\"")
            });
            let kind = written.map_err(|error| error.kind());
            seen.push((writer, name, kind, named, reached.len(), after));
            let kept = (Some("kept".to_owned()), Some(inode));
            expected.push((writer, name, Err(ErrorKind::InvalidInput), true, 0, kept));
        }
    }
    assert_eq!(
        seen, expected,
        "(the writer, the name, the write, the error names the name and the suffix, the steps reached, (the \
         text, the inode) of the entry at the name)"
    );
    let staged = reserved.map(|name| staged_record(name.as_bytes()).is_some());
    assert_eq!(staged, [false; 6], "no removal's name is a staging name");
    let mut written = Vec::new();
    for name in ["backup.removin", "backup.removing.bak", "removing"] {
        let dir = scratch("record-name-beside-removing");
        let held = HeldDirectory::open(&dir).unwrap();
        let wrote = Mappings::write_bytes_in(&held, OsStr::new(name), b"written");
        let wrote = wrote.map(|()| fs::read(dir.join(name)).ok());
        written.push((name, wrote.map_err(|error| error.kind())));
        fs::remove_dir_all(&dir).unwrap();
    }
    let records = ["backup.removin", "backup.removing.bak", "removing"]
        .map(|name| (name, Ok(Some(b"written".to_vec()))));
    assert_eq!(
        written, records,
        "a name short of the suffix is written, with the bytes that were given"
    );
}
