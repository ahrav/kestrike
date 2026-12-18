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

fn fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

/// `Foreign` marks an entry outside the owner's records. The sweep skips such entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Swept {
    Removed,
    Kept(&'static str),
    Foreign,
}

type Plant = fn(&Path);

const ROWS: [(&str, Plant, Swept); 19] = [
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
        "authority.tmp",
        |at| private(at, &authority_bytes()),
        Swept::Removed,
    ),
    (
        REFUSED,
        |at| private(at, &authority_bytes()),
        Swept::Removed,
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
    ("authority.tmp", fifo, Swept::Kept("a FIFO")),
    ("mappings.TMP", |at| private(at, b""), Swept::Kept(SPELLING)),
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
        let kept = swept(&HeldDirectory::open(&dir).unwrap(), owner, &OWNER_RECORDS);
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
    assert_eq!(kept[0].name(), None);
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
    let lock = OwnerLock::acquire(&dir).unwrap();
    let (kept, swept_names) = (reports(lock.kept()), listed(&dir));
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
