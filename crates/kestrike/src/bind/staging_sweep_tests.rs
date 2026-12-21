//! Opening an owner lock triggers the staging sweep.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::held_directory::HeldDirectory;
use super::lock::{OWNER_RECORDS, OwnerLock};
use super::mappings::{KeptStaging, Mappings, swept};
use super::mappings_tests::sample;
use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
use crate::failover::assignment_tests::record;

const REFUSED: &str =
    "authority-refused-0000000000000000000000000000000000000000000000000000000000000000.tmp";
const HELD: &str =
    "authority-unconfirmed-1111111111111111111111111111111111111111111111111111111111111111.tmp";
const PROOF: &str = "bytes its record's proof refuses";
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

/// `Foreign` marks an entry outside the owner's records. The sweep skips such entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swept {
    Removed,
    Kept(&'static str),
    Foreign,
}

type Plant = fn(&Path);

const ROWS: [(&str, Plant, Swept); 27] = [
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
        |at| drop(std::os::unix::net::UnixListener::bind(at).unwrap()),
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
            Swept::Removed => (vec!["mappings".to_owned()], vec![]),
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
    let mut expected =
        [REFUSED, HELD].map(|name| format!("kept the staging entry {name:?}: {PROOF}"));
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
        assert_eq!(reports(&kept), Vec::<String>::new(), "{count}");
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
            "kept the staging entry \"mappings.tmp\": its unlink failed",
        ),
        (
            RecordStep::DirectorySync,
            vec![],
            "the directory sync behind the staging sweep's unlinks failed",
        ),
    ];
    for (step, left, report) in rows {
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
        assert!(
            matches!(&reported[..], [line] if line.starts_with(report)),
            "{step:?}: {reported:?}"
        );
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
    assert_eq!(kept, Vec::<String>::new());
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

/// The record writers create a staging file as the calling thread's effective user, which can differ from the user
/// that `/proc/self` reports for the thread group's leader.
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
    let removed = listed(&dir);
    private(&dir.join("authority.tmp"), &authority_bytes());
    let opened = fs::File::open(&dir).unwrap();
    let at_leader = reports(&super::mappings::sweep_at(opened.as_fd(), &OWNER_RECORDS));
    private(&dir.join("mappings.tmp"), &mappings_bytes());
    super::mappings::PROCFS_USER.set(Some(("/proc/thread-self", other)));
    let at_thread = OwnerLock::acquire(&dir).map(|mut lock| reports(&lock.take_kept()));
    super::mappings::PROCFS_USER.set(None);
    let kept = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(acquired.unwrap(), Vec::<String>::new());
    assert_eq!(removed, ["bind.lock"]);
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
    let entry = dir.join("bind.lock");
    let ahead = super::replay_control::ahead_of("ownerLockLook", move || {
        fs::remove_file(&entry).unwrap();
        private(&entry, b"");
    });
    let refused = OwnerLock::acquire(&dir)
        .map(drop)
        .map_err(|error| error.kind());
    drop(ahead);
    let names = listed(&dir);
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(refused, Err(std::io::ErrorKind::Other));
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
        assert_eq!(reports(&kept), [""; 0], "{sweep}: no entry is reported");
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
