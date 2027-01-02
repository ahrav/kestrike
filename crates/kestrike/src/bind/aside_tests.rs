use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::aside::{ESCALATE, Unmoved, move_kept};
use super::cut_tests::{DEADLINE, LIFETIME, STRAY, handed, reached, rendezvous};
use super::fixture::{acquired_once_free, kept_moved_once_free};
use super::held_directory::HeldDirectory;
use super::lock::{LOCK_NAME, OwnerLock};
use super::mappings::STAGING_SUFFIX;
use super::record_step::{RecordStep, Scripted, scripted_run};
use super::supervise::{OPEN_NAME, REPORT_NAME};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::soak::STORE_DIR;
use crate::soak::store::DirectoryLock;

const REFUSED: &str =
    "authority-refused-0000000000000000000000000000000000000000000000000000000000000000.tmp";
const HELD: &str =
    "authority-unconfirmed-1111111111111111111111111111111111111111111111111111111111111111.tmp";
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn root(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")))
        .join(".tmp/kestrike-aside-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    super::prepare_state_dir(&base, owner).expect("premise: a base the move's path rule admits");
    crate::scratch::own_dir(&base, &format!("aside-{name}"), 0o700)
}

fn directory(at: &Path) {
    DirBuilder::new().mode(0o700).create(at).unwrap();
}

fn file(at: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(at)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

fn state_in(root: &Path) -> PathBuf {
    let state = root.join("state");
    directory(&state);
    file(&state.join(LOCK_NAME), b"");
    state
}

fn store_in(state: &Path) -> PathBuf {
    let store = state.join(STORE_DIR);
    directory(&store);
    store
}

fn bytes(name: &[u8]) -> OsString {
    OsString::from_vec(name.to_vec())
}

fn names(dir: &Path) -> Vec<OsString> {
    let mut names: Vec<OsString> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

fn inode(at: &Path) -> u64 {
    fs::symlink_metadata(at).unwrap().ino()
}

fn run(state: &Path) -> (Result<usize, Unmoved>, Vec<String>) {
    let mut lines = Vec::new();
    let ended = move_kept(state, &mut |line| lines.push(line));
    (ended, lines)
}

fn line(dir: &Path, name: &OsStr, to: &OsStr, kind: &str, digest: &str) -> String {
    let at = fs::symlink_metadata(dir.join(to)).unwrap();
    let (user, links, size) = (at.uid(), at.nlink(), at.len());
    let (device, inode) = (at.dev(), at.ino());
    format!(
        "moved the staging entry {name:?} to {to:?} in {dir:?}: {kind}, user {user}, names {links}, bytes {size}, device {device}, inode {inode}{digest}"
    )
}

fn legacy(name: &OsStr) -> OsString {
    let mut to = name.to_owned();
    to.push(".legacy");
    to
}

#[test]
fn each_staging_name_of_the_directory_s_users_moves_and_every_other_entry_stays() {
    let root = root("families");
    let state = state_in(&root);
    let store = store_in(&state);
    let listed = [
        "mappings.tmp",
        "authority.tmp",
        REFUSED,
        HELD,
        "ready.tmp",
        "end.tmp",
        "host.key.tmp",
        "assignment.tmp",
    ];
    let stored = [
        "watermark.tmp",
        "shard-1.tmp",
        "replacement-1.tmp",
        "standbys-2.tmp",
        "page-1-0.tmp",
        "volume-vol-0123456789abcdef0.tmp",
        "label.tmp",
    ];
    let beside = [
        "mappings",
        "keep.tmp",
        "-mappings.tmp",
        "mappings.tmp\nq",
        "mappings.tmp.legacyx",
        "watermark.tmp",
    ];
    for name in listed.iter().chain(&beside) {
        file(&state.join(name), name.as_bytes());
    }
    for name in stored
        .iter()
        .chain(&["keep.tmp", "mappings.tmp", "shard-0.tmp"])
    {
        file(&store.join(name), name.as_bytes());
    }
    let before: Vec<u64> = (listed.iter().map(|name| inode(&state.join(name))))
        .chain(stored.iter().map(|name| inode(&store.join(name))))
        .collect();
    let (ended, lines) = run(&state);
    let after: Vec<u64> = (listed
        .iter()
        .map(|name| state.join(format!("{name}.legacy"))))
    .chain(
        stored
            .iter()
            .map(|name| store.join(format!("{name}.legacy"))),
    )
    .map(|at| inode(&at))
    .collect();
    let mut left: Vec<OsString> = (beside.iter().map(OsString::from))
        .chain(
            listed
                .iter()
                .map(|name| OsString::from(format!("{name}.legacy"))),
        )
        .chain([LOCK_NAME, STORE_DIR].map(OsString::from))
        .collect();
    left.sort();
    let mut kept: Vec<OsString> = (["keep.tmp", "mappings.tmp", "shard-0.tmp"].map(OsString::from))
        .into_iter()
        .chain(
            stored
                .iter()
                .map(|name| OsString::from(format!("{name}.legacy"))),
        )
        .collect();
    kept.sort();
    let (in_state, in_store) = (names(&state), names(&store));
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (ended, lines.len()),
        (Ok(15), 15),
        "a run that covers the owner lock's records alone leaves the client's, the owner's and the store's"
    );
    assert_eq!(
        after, before,
        "each entry stands under its .legacy name as the file it was"
    );
    assert_eq!(
        (in_state, in_store),
        (left, kept),
        "a run that takes every name ending in .tmp, or a store's record in the state directory, moves an entry no sweep acts on"
    );
}

/// A run lists no staging name of a supervisor's two staged files: the report file, which a supervisor's
/// agent replaces at each seal with no owner lock held, and the open file. With an entry standing under
/// each staging name beside the two files, as a replacement that was cut ahead of its rename leaves one, a
/// run moves nothing, tells no line, ends `Ok(0)` and leaves each of the four entries under its name as
/// the file it was. A listing that took either staging name would move that entry here, and beside a
/// supervisor that seals it would refuse the run where the rename took the name between the listing and
/// the run's first look.
#[test]
fn a_run_lists_neither_staging_name_of_a_supervisor_s_report_and_open_file() {
    let root = root("supervised");
    let state = state_in(&root);
    let staged = |name: &str| format!("{name}{STAGING_SUFFIX}");
    let entries = [
        REPORT_NAME.to_owned(),
        staged(REPORT_NAME),
        OPEN_NAME.to_owned(),
        staged(OPEN_NAME),
    ];
    for name in &entries {
        file(&state.join(name), name.as_bytes());
    }
    // The inode under each name, and `None` for a name that links nothing.
    let inodes = || -> Vec<Option<u64>> {
        let at = |name: &String| fs::symlink_metadata(state.join(name)).ok();
        (entries.iter().map(|name| at(name).map(|at| at.ino()))).collect()
    };
    let before = inodes();
    let (ended, lines) = run(&state);
    let after = inodes();
    let in_state = names(&state);
    fs::remove_dir_all(root).unwrap();
    assert_eq!((ended, lines), (Ok(0), Vec::new()));
    assert_eq!(after, before, "each entry is the file it was");
    let mut left: Vec<OsString> = (entries.iter().map(OsString::from))
        .chain([OsString::from(LOCK_NAME)])
        .collect();
    left.sort();
    assert_eq!(in_state, left);
}

#[test]
fn an_empty_entry_reads_as_a_regular_file_with_the_digest_of_no_bytes_and_moves() {
    let root = root("empty");
    let state = state_in(&root);
    file(&state.join("mappings.tmp"), b"");
    file(&state.join("authority.tmp"), b"abc");
    let (ended, lines) = run(&state);
    let name = |name: &str| OsString::from(name);
    let expected = [
        line(
            &state,
            &name("authority.tmp"),
            &name("authority.tmp.legacy"),
            "regular file",
            &format!(", sha256 {ABC}"),
        ),
        line(
            &state,
            &name("mappings.tmp"),
            &name("mappings.tmp.legacy"),
            "regular file",
            &format!(", sha256 {EMPTY}"),
        ),
    ];
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (ended, lines),
        (Ok(2), expected.to_vec()),
        "a run whose lock sweeps removes the empty file, and one that reads a type as stat prints it reads `regular empty file`"
    );
}

#[test]
fn a_moved_line_and_five_refusals_show_their_directory_with_the_bytes_outside_printable_ascii_escaped()
 {
    let root = root("escaped");
    let state = root.join("k\u{e9}b\u{a0}");
    directory(&state);
    file(&state.join(LOCK_NAME), b"");
    file(&state.join("mappings.tmp"), b"abc");
    let (moved, lines) = run(&state);
    let unlocked = root.join("j\u{430}");
    directory(&unlocked);
    let (refused, _) = run(&unlocked);
    let refusal = |ended: Result<usize, Unmoved>| match ended {
        Err(Unmoved::Refused(causes)) => causes,
        other => panic!("a run that a refusal ends: {other:?}"),
    };
    file(&state.join("authority.tmp"), b"abc");
    super::held_directory::UNREAD.set(Some(libc::EIO));
    let unread = refusal(kept_moved_once_free(&state).0);
    super::held_directory::UNREAD.take();
    let store = store_in(&state);
    file(&store.join("shard-1.tmp"), b"abc");
    symlink(format!("{STORE_DIR}/shard-1.tmp"), state.join("host.key")).unwrap();
    let led = refusal(kept_moved_once_free(&state).0);
    fs::remove_file(state.join("host.key")).unwrap();
    fs::set_permissions(&store, fs::Permissions::from_mode(0o750)).unwrap();
    let reached = refusal(kept_moved_once_free(&state).0);
    fs::set_permissions(&store, fs::Permissions::from_mode(0o700)).unwrap();
    let holder = acquired_once_free(&state).unwrap();
    let held = refusal(run(&state).0);
    drop(holder);
    let shown = |escaped: &str| format!("\"{}/{escaped}\"", root.display());
    fs::remove_dir_all(&root).unwrap();
    let Err(Unmoved::Refused(causes)) = refused else {
        panic!("a run in a directory whose lock no process took: {refused:?}");
    };
    let refusals = [&causes, &unread, &led, &reached, &held];
    let raw: Vec<&String> = (lines.iter().chain(refusals.into_iter().flatten()))
        .filter(|line| !line.bytes().all(|byte| (b' '..=b'~').contains(&byte)))
        .collect();
    assert_eq!(
        raw,
        Vec::<&String>::new(),
        "the lines that hold a byte outside printable ASCII"
    );
    assert_eq!(moved, Ok(1));
    let dir = shown(r"k\xc3\xa9b\xc2\xa0");
    let store_dir = shown(&format!(r"k\xc3\xa9b\xc2\xa0/{STORE_DIR}"));
    let moved_in = format!(" in {dir}: regular file, ");
    let untaken = format!("the lock of {} was not taken; ", shown(r"j\xd0\xb0"));
    assert!(
        lines.len() == 1 && lines[0].contains(&moved_in) && causes[1].starts_with(&untaken),
        "{lines:?} {causes:?}"
    );
    let expected = [
        format!("left the staging entry \"authority.tmp\" in {dir}: "),
        format!(
            "the symbolic link \"host.key\" in {dir} leads to the staging entry \"shard-1.tmp\" in {store_dir}, "
        ),
        format!("the store directory {store_dir}: its mode "),
        format!("a bind, a release, a client, a soak or an owner holds the lock of {dir}; "),
    ];
    let printed = [&unread[0], &led[0], &reached[0], &held[1]];
    for (line, opening) in printed.into_iter().zip(&expected) {
        assert!(line.starts_with(opening), "{line:?} opens with {opening:?}");
    }
}

#[test]
fn entries_whose_names_open_alike_each_move_to_a_legacy_name_of_their_own_bytes() {
    let root = root("alike");
    let state = state_in(&root);
    let alike = [
        bytes(b"MAPPINGS.TMP"),
        bytes(b"mappings.tmp"),
        bytes(b"mappings.tmp."),
        bytes(b"mappings.tmp\xff"),
        bytes(b"mappings.tmp\xff\xfe"),
    ];
    for name in &alike {
        file(&state.join(name), name.as_bytes());
    }
    let before: Vec<u64> = alike.iter().map(|name| inode(&state.join(name))).collect();
    let (ended, lines) = run(&state);
    let after: Vec<u64> = (alike.iter())
        .map(|name| inode(&state.join(legacy(name))))
        .collect();
    let expected: Vec<String> = (alike.iter())
        .map(|name| {
            let digest = fs::read(state.join(legacy(name))).unwrap();
            assert_eq!(digest, name.as_bytes(), "premise: each file holds its name");
            let shown = line(&state, name, &legacy(name), "regular file", "");
            shown[..shown.len()].to_owned()
        })
        .collect();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(ended, Ok(5));
    assert_eq!(
        after, before,
        "a run that takes the entry whose name opens with the kept line's run of letters moves one entry for another"
    );
    for (line, expected) in lines.iter().zip(&expected) {
        assert!(
            line.starts_with(expected.as_str()) && line[expected.len()..].starts_with(", sha256 "),
            "{line}"
        );
    }
    assert!(
        lines[3].contains(r#""mappings.tmp\xFF" to "mappings.tmp\xFF.legacy""#),
        "a run that carries a name as text opens another name than the entry's: {}",
        lines[3]
    );
}

#[test]
fn a_directory_a_fifo_a_socket_and_a_link_each_move_as_what_they_are_and_none_is_opened_for_data() {
    let root = root("types");
    let state = state_in(&root);
    directory(&state.join("mappings.tmp"));
    file(&state.join("mappings.tmp").join("inner"), b"abc");
    let fifo = std::ffi::CString::new(state.join("authority.tmp").as_os_str().as_bytes()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    // The listener stands until the run has ended, so a move that refuses a socket in use fails the case.
    let held = fs::File::open(&state).unwrap();
    let address = super::replay_control::address(&held, Path::new("ready.tmp"));
    let listener = std::os::unix::net::UnixListener::bind(address).unwrap();
    symlink("absent/target", state.join("end.tmp")).unwrap();
    let (ended, lines) = run(&state);
    drop(listener);
    let name = |name: &str| OsString::from(name);
    let expected: Vec<String> = [
        ("authority.tmp", "FIFO"),
        ("end.tmp", "symbolic link"),
        ("mappings.tmp", "directory"),
        ("ready.tmp", "socket"),
    ]
    .iter()
    .map(|(from, kind)| {
        line(
            &state,
            &name(from),
            &name(&format!("{from}.legacy")),
            kind,
            "",
        )
    })
    .collect();
    let inner = fs::read(state.join("mappings.tmp.legacy").join("inner"));
    let target = fs::read_link(state.join("end.tmp.legacy"));
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (ended, lines),
        (Ok(4), expected),
        "a run that moves regular files alone leaves an entry that refuses every later write of its record"
    );
    assert_eq!(inner.unwrap(), b"abc");
    assert_eq!(target.unwrap(), Path::new("absent/target"));
}

#[test]
fn a_link_where_a_receipt_check_follows_one_stays_and_the_run_renames_nothing() {
    let root = root("followed");
    let state = state_in(&root);
    let store = store_in(&state);
    file(&state.join("mappings.tmp"), b"abc");
    file(&store.join("shard-1.tmp"), b"abc");
    symlink("absent", state.join(HELD)).unwrap();
    symlink("absent", store.join("watermark.tmp")).unwrap();
    let before = (names(&state), names(&store));
    let (ended, lines) = run(&state);
    let after = (names(&state), names(&store));
    fs::remove_dir_all(&root).unwrap();
    let link = "a symbolic link at a name where a soak's receipt check follows a link, under a .legacy name as well";
    let left = |name: &str, dir: &Path| {
        format!("left the staging entry {name:?} in {dir:?}: {link}; {ESCALATE}")
    };
    assert_eq!(
        (ended, lines),
        (
            Err(Unmoved::Refused(vec![
                left(HELD, &state),
                left("watermark.tmp", &store)
            ])),
            Vec::new()
        ),
        "a run that moves such a link leaves the receipt check's refusal standing under the .legacy name"
    );
    assert_eq!(after, before, "a refused run renames no entry");
}

#[test]
fn an_entry_of_another_user_moves_with_its_user_read_where_the_host_can_make_one() {
    let root = root("user");
    let state = state_in(&root);
    let at = state.join("mappings.tmp");
    file(&at, b"abc");
    let other = fs::metadata(&state).unwrap().uid() + 1;
    let given = std::os::unix::fs::chown(&at, Some(other), None);
    let made = match &given {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => false,
        Err(error) => {
            panic!("the change of the entry's user failed otherwise than by EPERM: {error}")
        }
    };
    let (ended, lines) = match made {
        true => run(&state),
        false => {
            println!("not run: this user may give no file to user {other}");
            (Ok(1), Vec::new())
        }
    };
    let user = fs::symlink_metadata(state.join("mappings.tmp.legacy")).map(|at| at.uid());
    fs::remove_dir_all(root).unwrap();
    if made {
        assert_eq!(
            (ended, user.ok()),
            (Ok(1), Some(other)),
            "a run that takes its own user's files alone leaves the entry every later start refuses over"
        );
        assert!(lines[0].contains(&format!(", user {other}, ")), "{lines:?}");
    }
}

#[test]
fn a_taken_legacy_name_stays_as_it_stood_and_the_entry_moves_to_the_next_free_one() {
    let root = root("taken");
    let state = state_in(&root);
    file(&state.join("mappings.tmp"), b"abc");
    file(&state.join("mappings.tmp.legacy"), b"first");
    directory(&state.join("mappings.tmp.2.legacy"));
    symlink("absent", state.join("mappings.tmp.3.legacy")).unwrap();
    let moved = inode(&state.join("mappings.tmp"));
    let (ended, _) = run(&state);
    let stood = (
        fs::read(state.join("mappings.tmp.legacy")).unwrap(),
        fs::metadata(state.join("mappings.tmp.2.legacy"))
            .unwrap()
            .is_dir(),
        fs::read_link(state.join("mappings.tmp.3.legacy")).unwrap(),
    );
    let placed = inode(&state.join("mappings.tmp.4.legacy"));
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        (ended, placed, stood),
        (
            Ok(1),
            moved,
            (b"first".to_vec(), true, PathBuf::from("absent"))
        ),
        "a run whose rename replaces an entry, or enters a directory, at the .legacy name loses the entry an earlier run moved"
    );
}

#[test]
fn a_directory_with_no_lock_file_is_refused_and_the_run_makes_none() {
    let root = root("unlocked");
    let state = root.join("state");
    directory(&state);
    file(&state.join("mappings.tmp"), b"");
    let (ended, _) = run(&state);
    let after = names(&state);
    fs::remove_dir_all(root).unwrap();
    let Err(Unmoved::Refused(causes)) = ended else {
        panic!("a run in a directory whose lock no process took: {ended:?}");
    };
    assert!(
        causes[0].starts_with("Lock(Custom { kind: NotFound,") && causes[1].contains("--state-dir"),
        "{causes:?}"
    );
    assert_eq!(
        after,
        [OsString::from("mappings.tmp")],
        "a run that takes the lock as a bind does makes a lock file in a mistyped directory and sweeps its empty file away"
    );
}

#[test]
fn a_state_directory_another_user_can_write_is_refused_by_the_bind_s_path_rule() {
    let root = root("shared");
    let state = state_in(&root);
    file(&state.join("mappings.tmp"), b"abc");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o770)).unwrap();
    let (ended, _) = run(&state);
    let absent = run(&root.join("absent")).0;
    let after = (names(&state), names(&root));
    fs::remove_dir_all(&root).unwrap();
    let rule = format!(
        "{} must be root's or the owner's, writable by them alone, on a local file system type",
        state.display()
    );
    assert_eq!(
        ended,
        Err(Unmoved::Refused(vec![rule])),
        "a run with no path rule renames entries in a directory whose entries another user can replace"
    );
    let Err(Unmoved::Refused(causes)) = absent else {
        panic!("a run over a path that names no entry: {absent:?}");
    };
    assert!(causes[0].starts_with("the state directory "), "{causes:?}");
    assert_eq!(
        after,
        (
            [LOCK_NAME, "mappings.tmp"].map(OsString::from).to_vec(),
            vec![OsString::from("state")]
        ),
        "a refused run renames nothing and makes no directory"
    );
}

#[test]
fn a_store_directory_whose_lock_a_store_value_holds_refuses_the_run_whole() {
    let _live = super::fixture::Live::enter();
    let root = root("store-lock");
    let state = state_in(&root);
    let store = store_in(&state);
    file(&state.join("mappings.tmp"), b"abc");
    file(&store.join("watermark.tmp"), b"abc");
    let held = DirectoryLock::held(&HeldDirectory::open(&store).unwrap()).unwrap();
    let (ended, _) = run(&state);
    drop(held);
    let freed = kept_moved_once_free(&state).0;
    fs::remove_dir_all(root).unwrap();
    let Err(Unmoved::Refused(causes)) = ended else {
        panic!("a run beside a store value that holds the store directory's lock: {ended:?}");
    };
    assert!(
        causes[0] == "Lock(Kind(WouldBlock)): operation would block"
            && causes[1].contains(STORE_DIR),
        "a run that takes the owner lock alone moves a store's staging entry under a store value, and one that prints another code for a held store lock sends its operator to escalation: {causes:?}"
    );
    assert_eq!(freed, Ok(2));
}

fn left(name: &OsStr, dir: &Path, cause: &str) -> String {
    format!("left the staging entry {name:?} in {dir:?}: {cause}; {ESCALATE}")
}

fn planted_at(step: RecordStep, nth: usize, from: PathBuf, to: PathBuf) -> impl FnMut(RecordStep) {
    let mut seen = 0;
    move |at| {
        seen += usize::from(at == step);
        if at == step && seen == nth {
            fs::rename(&from, &to).expect("premise: the planted file takes the staging name");
        }
    }
}

#[test]
fn an_entry_replaced_between_its_pin_and_its_rename_stays_and_the_run_renames_nothing() {
    let root = root("replaced");
    let state = state_in(&root);
    let name = OsString::from("mappings.tmp");
    file(&state.join(&name), b"abc");
    file(&root.join("planted"), b"planted");
    let plant = planted_at(
        RecordStep::Probe,
        1,
        root.join("planted"),
        state.join(&name),
    );
    let ((ended, lines), _) = scripted_run(&[], plant, || run(&state));
    let after = (names(&state), fs::read(state.join(&name)).unwrap());
    fs::remove_dir_all(&root).unwrap();
    let changed = "its name links another file than the one pinned";
    assert_eq!(
        (ended, lines),
        (
            Err(Unmoved::Refused(vec![left(&name, &state, changed)])),
            Vec::new()
        ),
        "a run that renames by name alone moves a file it never read"
    );
    assert_eq!(
        after,
        (
            [LOCK_NAME, "mappings.tmp"].map(OsString::from).to_vec(),
            b"planted".to_vec()
        )
    );
}

#[test]
fn an_entry_replaced_between_the_last_look_and_the_rename_stops_the_run_unconfirmed() {
    let root = root("swapped");
    let state = state_in(&root);
    let name = OsString::from("mappings.tmp");
    file(&state.join(&name), b"abc");
    file(&state.join("ready.tmp"), b"abc");
    file(&root.join("planted"), b"planted");
    let plant = planted_at(
        RecordStep::Rename,
        1,
        root.join("planted"),
        state.join(&name),
    );
    let ((ended, lines), _) = scripted_run(&[], plant, || run(&state));
    let after = (names(&state), fs::read(state.join(legacy(&name))).unwrap());
    fs::remove_dir_all(&root).unwrap();
    let to = legacy(&name);
    let unconfirmed = format!(
        "renamed the staging entry {name:?} to {to:?} in {state:?}, and the read behind the rename did not confirm it: the new name links another file than the one pinned; {ESCALATE}"
    );
    assert_eq!(
        (ended, lines),
        (Err(Unmoved::Stopped(1, unconfirmed)), Vec::new()),
        "a run that trusts its rename reports the planted file as the entry it read, and goes on"
    );
    assert_eq!(
        after,
        (
            [LOCK_NAME, "mappings.tmp.legacy", "ready.tmp"]
                .map(OsString::from)
                .to_vec(),
            b"planted".to_vec()
        )
    );
}

#[test]
fn a_rename_that_fails_leaves_its_entry_and_ends_refused_first_and_stopped_behind_a_rename() {
    let long = bytes(&[&b"mappings.tmp"[..], &[0xff; 240]].concat());
    let failed = |dir: &Path| {
        let error = std::io::Error::from_raw_os_error(libc::ENAMETOOLONG);
        let cause = format!("its rename to {:?} failed: {error}", legacy(&long));
        left(&long, dir, &cause)
    };
    let root = root("unrenamed");
    let alone = state_in(&root);
    file(&alone.join(&long), b"abc");
    let first = run(&alone);
    let first_after = names(&alone);
    let beside = root.join("beside");
    directory(&beside);
    file(&beside.join(LOCK_NAME), b"");
    file(&beside.join(&long), b"abc");
    file(&beside.join("mappings.tmp"), b"abc");
    let second = run(&beside);
    let second_after = names(&beside);
    let expected = (failed(&alone), failed(&beside));
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        first,
        (Err(Unmoved::Refused(vec![expected.0])), Vec::new()),
        "a run that takes a failed rename for a taken name tries each .legacy name and names another cause"
    );
    assert_eq!(first_after, [OsString::from(LOCK_NAME), long.clone()]);
    assert_eq!(
        (second.0, second.1.len()),
        (Err(Unmoved::Stopped(1, expected.1)), 1),
        "a run that ends refused behind a rename says nothing moved over a moved entry"
    );
    assert_eq!(
        second_after,
        [
            OsString::from(LOCK_NAME),
            OsString::from("mappings.tmp.legacy"),
            long
        ]
    );
}

#[test]
fn a_sync_that_fails_stops_the_run_and_a_second_run_syncs_both_directories_with_nothing_to_move() {
    let _live = super::fixture::Live::enter();
    let root = root("unsynced");
    let state = state_in(&root);
    let store = store_in(&state);
    file(&state.join("mappings.tmp"), b"abc");
    file(&store.join("watermark.tmp"), b"abc");
    let refused = [(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let ((ended, lines), _) = scripted_run(&refused, |_| {}, || run(&state));
    let between = (names(&state), names(&store));
    let ((again, _), steps) = scripted_run(&[], |_| {}, || kept_moved_once_free(&state));
    let after = (names(&state), names(&store));
    fs::remove_dir_all(&root).unwrap();
    let error = std::io::Error::from_raw_os_error(libc::EIO);
    let unsynced = format!(
        "the sync of {state:?} failed: {error}; {ESCALATE}: a later run that ends at 0 shows nothing of the renames this sync covered"
    );
    assert_eq!(
        (ended, lines.len()),
        (Err(Unmoved::Stopped(2, unsynced)), 2),
        "a run that ends 0 over a failed sync reports a move that a power cut can undo"
    );
    let moved = (
        [LOCK_NAME, "mappings.tmp.legacy", STORE_DIR]
            .map(OsString::from)
            .to_vec(),
        vec![OsString::from("watermark.tmp.legacy")],
    );
    assert_eq!((&between, &after), (&moved, &moved));
    assert_eq!(
        (again, steps),
        (
            Ok(0),
            vec![
                (RecordStep::DirectoryOpen, None),
                (RecordStep::DirectorySync, None),
                (RecordStep::DirectoryOpen, None),
                (RecordStep::DirectorySync, None),
            ]
        ),
        "a second run that syncs only what it moved leaves the first run's renames to a power cut"
    );
}

const HOLDER: &str =
    "bind::aside_tests::a_child_holds_the_owner_lock_of_the_directory_it_is_handed";
const MOVER: &str = "bind::aside_tests::a_child_runs_the_move_to_the_cut_it_is_handed";
const STATE: &str = "KESTRIKE_ASIDE_STATE";
const CUT: &str = "KESTRIKE_ASIDE_CUT";
const ROUNDS: usize = 20;

#[test]
fn a_child_holds_the_owner_lock_of_the_directory_it_is_handed() {
    if !exact_child::is_child(HOLDER) {
        return;
    }
    exact_child::report(&exact_child::entered(HOLDER));
    let _lock = OwnerLock::acquire(&handed(STATE)).expect("premise: the child takes the lock");
    rendezvous("held");
}

#[test]
fn a_child_runs_the_move_to_the_cut_it_is_handed() {
    if !exact_child::is_child(MOVER) {
        return;
    }
    exact_child::report(&exact_child::entered(MOVER));
    let state = handed(STATE);
    let site = match std::env::var(CUT)
        .expect("premise: the cut is named")
        .as_str()
    {
        "rename" => Some(RecordStep::Rename),
        "sync" => Some(RecordStep::DirectorySync),
        _ => None,
    };
    let cut = move |at: RecordStep| {
        if Some(at) == site {
            rendezvous("at")
        }
    };
    let ((ended, _), _) = scripted_run(&[], cut, || run(&state));
    exact_child::report(&format!("ended {ended:?}"));
    rendezvous("returned");
}

fn killed_at(id: &str, state: &Path, cut: &str, site: &'static str) -> Vec<String> {
    let lifetime = LIFETIME.as_millis().to_string();
    let env = [
        (STATE, state.as_os_str()),
        (CUT, OsStr::new(cut)),
        (STRAY, OsStr::new(&lifetime)),
    ];
    let mut child = ExactChild::spawn(id, &env).expect("premise: the child starts");
    let until = Instant::now() + DEADLINE;
    let mut reports = Vec::new();
    while let Some(report) = child.next_report(until) {
        let at = report == reached(site);
        reports.push(report);
        if at {
            let outcome = child.kill();
            let killed = matches!(
                outcome,
                Outcome::Crashed {
                    signal: libc::SIGKILL,
                    ..
                }
            );
            assert!(killed, "{outcome:?}");
            return reports;
        }
    }
    let outcome = child.finish(until);
    panic!("the child did not reach {site} within {DEADLINE:?}: {reports:?}\n{outcome:?}");
}

#[test]
fn a_run_beside_a_process_that_holds_the_lock_refuses_as_a_second_bind_does_and_renames_nothing() {
    for round in 0..ROUNDS {
        let root = root("held");
        let state = state_in(&root);
        file(&state.join("mappings.tmp"), b"abc");
        let lifetime = LIFETIME.as_millis().to_string();
        let env = [(STATE, state.as_os_str()), (STRAY, OsStr::new(&lifetime))];
        let mut holder = ExactChild::spawn(HOLDER, &env).expect("premise: the holder starts");
        let until = Instant::now() + DEADLINE;
        let mut held = false;
        while !held {
            let Some(report) = holder.next_report(until) else {
                break;
            };
            held = report == reached("held");
        }
        let (ended, lines) = run(&state);
        let beside = names(&state);
        let outcome = holder.kill();
        let freed = run(&state).0;
        fs::remove_dir_all(root).unwrap();
        assert!(
            held,
            "round {round}: the holder reports its lock: {outcome:?}"
        );
        let act = format!(
            "a bind, a release, a client, a soak or an owner holds the lock of {state:?}; run the command again once that process has ended"
        );
        assert_eq!(
            (ended, lines),
            (
                Err(Unmoved::Refused(vec![
                    "Lock(Kind(WouldBlock)): operation would block".to_owned(),
                    act
                ])),
                Vec::new()
            ),
            "round {round}: a run that moves without the lock renames an entry under a process that writes the directory"
        );
        assert_eq!(beside, [LOCK_NAME, "mappings.tmp"].map(OsString::from));
        assert_eq!(freed, Ok(1), "round {round}");
    }
}

#[test]
fn a_run_killed_ahead_of_its_rename_ahead_of_its_sync_or_behind_it_is_finished_by_a_second_run() {
    let moved = ["authority.tmp.legacy", LOCK_NAME, "mappings.tmp.legacy"].map(OsString::from);
    for round in 0..ROUNDS {
        for (cut, site) in [("rename", "at"), ("sync", "at"), ("none", "returned")] {
            let root = root("cut");
            let state = state_in(&root);
            file(&state.join("authority.tmp"), b"abc");
            file(&state.join("mappings.tmp"), b"");
            let before = names(&state);
            let files = ["authority.tmp", "mappings.tmp"].map(|name| inode(&state.join(name)));
            let reports = killed_at(MOVER, &state, cut, site);
            let killed = names(&state);
            let undone = cut == "sync" && round % 2 == 1;
            if undone {
                fs::rename(
                    state.join("mappings.tmp.legacy"),
                    state.join("mappings.tmp"),
                )
                .unwrap();
            }
            let ((ended, _), steps) = scripted_run(&[], |_| {}, || run(&state));
            let after = names(&state);
            let placed = ["authority.tmp.legacy", "mappings.tmp.legacy"]
                .map(|name| inode(&state.join(name)));
            fs::remove_dir_all(root).unwrap();
            let (stood, finished) = match (cut, undone) {
                ("rename", _) => (&before[..], Ok(2)),
                (_, true) => (&moved[..], Ok(1)),
                _ => (&moved[..], Ok(0)),
            };
            assert_eq!(
                killed, stood,
                "round {round} {cut}: a run that sweeps or writes ahead of its rename leaves another directory at the kill: {reports:?}"
            );
            assert_eq!(
                (ended, &after[..], placed),
                (finished, &moved[..], files),
                "round {round} {cut}: a second run takes a .legacy name for a staging name, or leaves the entry a power cut put back"
            );
            assert_eq!(
                steps.last(),
                Some(&(RecordStep::DirectorySync, None)),
                "round {round} {cut}: a second run with nothing to move that skips its sync leaves the killed run's rename to a power cut"
            );
        }
    }
}

#[test]
fn a_path_that_names_another_directory_behind_its_admission_is_refused_under_the_lock() {
    let root = root("retargeted");
    let state = state_in(&root);
    file(&state.join("mappings.tmp"), b"abc");
    let shared = root.join("shared");
    directory(&shared);
    file(&shared.join(LOCK_NAME), b"");
    file(&shared.join("mappings.tmp"), b"abc");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o770)).unwrap();
    let (aside, named, target) = (root.join("aside"), state.clone(), shared.clone());
    let swapped = super::replay_control::ahead_of("ownerLockOpen", move || {
        fs::rename(&named, &aside).expect("premise: the admitted directory leaves its name");
        symlink(&target, &named).expect("premise: a link takes the admitted name");
    });
    let (ended, lines) = run(&state);
    drop(swapped);
    let after = (names(&root.join("aside")), names(&shared));
    fs::remove_dir_all(&root).unwrap();
    let rule = format!(
        "{} must be root's or the owner's, writable by them alone, on a local file system type",
        shared.display()
    );
    assert_eq!(
        (ended, lines),
        (Err(Unmoved::Refused(vec![rule])), Vec::new()),
        "a run that holds its path to the rule ahead of the lock alone renames entries in a directory that fails it"
    );
    let stood = [LOCK_NAME, "mappings.tmp"].map(OsString::from).to_vec();
    assert_eq!(after, (stood.clone(), stood));
}

/// The run acts in the directory that its walk under the lock judged. The directory's owner moves the name
/// three times. The admitted directory holds it at the run's first walk. A directory that fails the rule
/// takes it ahead of the lock's open and keeps it until the lock has looked at the path. The admitted
/// directory is back for the walk under the lock, and the other directory takes the name again at that
/// walk's end. The lock then holds a directory that no walk judged, and the path names that directory once
/// more. A run that looked the path up again behind its walk, and held the lock's directory against that
/// lookup, would rename the entries of the directory that fails the rule.
#[test]
fn a_name_that_is_moved_behind_the_walk_under_the_lock_is_refused_and_nothing_is_renamed() {
    use super::replay_control::ahead_of;
    let root = root("moved-behind");
    let state = state_in(&root);
    file(&state.join("mappings.tmp"), b"abc");
    let shared = root.join("shared");
    directory(&shared);
    file(&shared.join(LOCK_NAME), b"");
    file(&shared.join("mappings.tmp"), b"abc");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o770)).unwrap();
    let aside = root.join("aside");
    // Each move parks the directory that holds the name at `to` and gives the name to the one at `from`.
    let moves = |from: &Path, to: &Path| {
        let (state, from, to) = (state.clone(), from.to_owned(), to.to_owned());
        move || {
            fs::rename(&state, &to).expect("premise: the directory leaves the name");
            fs::rename(&from, &state).expect("premise: the other directory takes the name");
        }
    };
    let (taken, given_back, taken_again) = (
        moves(&shared, &aside),
        moves(&aside, &shared),
        moves(&shared, &aside),
    );
    let swapped = ahead_of("ownerLockOpen", move || {
        taken();
        std::mem::forget(ahead_of("ownerLockLook", move || {
            given_back();
            std::mem::forget(ahead_of("walkEnd", taken_again));
        }));
    });
    let (ended, lines) = run(&state);
    drop(swapped);
    let after = (names(&aside), names(&state), shared.exists());
    let unjudged = fs::metadata(&state).unwrap().mode() & 0o777;
    fs::remove_dir_all(&root).unwrap();
    let other = format!(
        "the state directory \"{}\" names another directory than the one its lock holds; {ESCALATE}",
        state.display()
    );
    assert_eq!(
        (ended, lines, unjudged),
        (Err(Unmoved::Refused(vec![other])), Vec::new(), 0o770),
        "(the run, its lines, the mode of the directory the path names at the end): a run that holds its \
         lock's directory against a second lookup of the path renames entries in a directory no walk judged"
    );
    let stood = [LOCK_NAME, "mappings.tmp"].map(OsString::from).to_vec();
    assert_eq!(after, (stood.clone(), stood, false));
}

#[test]
fn an_entry_whose_mount_is_unread_is_refused_ahead_of_its_read_and_nothing_is_renamed() {
    let root = root("unplaced");
    let state = state_in(&root);
    file(&state.join("authority.tmp"), b"abc");
    file(&state.join("mappings.tmp"), b"abc");
    super::held_directory::UNREAD.set(Some(libc::EIO));
    let (ended, lines) = run(&state);
    let unused = super::held_directory::UNREAD.take();
    let after = names(&state);
    fs::remove_dir_all(root).unwrap();
    let error = std::io::Error::from_raw_os_error(libc::EIO);
    let cause = format!(
        "its open failed: the mount of the file authority.tmp or of its directory could not be read: {error}"
    );
    assert_eq!(
        (ended, lines, unused),
        (
            Err(Unmoved::Refused(vec![left(
                OsStr::new("authority.tmp"),
                &state,
                &cause
            )])),
            Vec::new(),
            None
        ),
        "a run that pins an entry with no look at its mount reads and renames a file mounted at a staging name"
    );
    assert_eq!(
        after,
        ["authority.tmp", LOCK_NAME, "mappings.tmp"].map(OsString::from)
    );
}

#[test]
fn a_store_directory_that_its_group_can_reach_is_refused_and_nothing_is_renamed() {
    let root = root("store-mode");
    let state = state_in(&root);
    let store = store_in(&state);
    file(&state.join("mappings.tmp"), b"abc");
    file(&store.join("shard-1.tmp"), b"abc");
    fs::set_permissions(&store, fs::Permissions::from_mode(0o750)).unwrap();
    let (ended, lines) = run(&state);
    let after = (names(&state), names(&store));
    fs::remove_dir_all(root).unwrap();
    let cause = format!(
        "the store directory {store:?}: its mode gives its group or other users a permission; {ESCALATE}"
    );
    assert_eq!(
        (ended, lines),
        (Err(Unmoved::Refused(vec![cause])), Vec::new()),
        "a run that takes any directory at the store's name renames entries in one the soak refuses as its store"
    );
    assert_eq!(
        after,
        (
            [LOCK_NAME, "mappings.tmp", STORE_DIR]
                .map(OsString::from)
                .to_vec(),
            vec![OsString::from("shard-1.tmp")]
        )
    );
}

const RETAINED: &str =
    "authority-refused-2222222222222222222222222222222222222222222222222222222222222222";

fn led(link: &str, at: &Path, entry: &str, dir: &Path) -> String {
    format!(
        "the symbolic link {link:?} in {at:?} leads to the staging entry {entry:?} in {dir:?}, and a move of that entry leaves the link with no target; {ESCALATE}"
    )
}

#[test]
fn a_link_that_leads_to_an_entry_the_run_would_move_refuses_the_run_and_renames_nothing() {
    let root = root("led");
    let state = state_in(&root);
    let store = store_in(&state);
    file(&state.join("mappings.tmp"), b"abc");
    file(&store.join("shard-1.tmp"), b"abc");
    directory(&state.join("authority.tmp"));
    file(&state.join("authority.tmp/inner"), b"abc");
    let links = [
        (state.join(RETAINED), PathBuf::from("mappings.tmp")),
        (
            state.join("assignment"),
            PathBuf::from("authority.tmp/inner"),
        ),
        (state.join("first"), PathBuf::from("second")),
        (
            state.join("host.key"),
            PathBuf::from("soak-store/shard-1.tmp"),
        ),
        (state.join("second"), state.join("mappings.tmp")),
        (store.join("alias"), PathBuf::from("./shard-1.tmp")),
    ];
    for (link, target) in &links {
        symlink(target, link).unwrap();
    }
    let resolved = || links.each_ref().map(|(link, _)| fs::metadata(link).is_ok());
    let before = (names(&state), names(&store), resolved());
    let (ended, lines) = run(&state);
    let after = (names(&state), names(&store), resolved());
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        (ended, lines),
        (
            Err(Unmoved::Refused(vec![
                led("assignment", &state, "authority.tmp", &state),
                led(RETAINED, &state, "mappings.tmp", &state),
                led("first", &state, "mappings.tmp", &state),
                led("host.key", &state, "shard-1.tmp", &store),
                led("second", &state, "mappings.tmp", &state),
                led("alias", &store, "shard-1.tmp", &store),
            ])),
            Vec::new()
        ),
        "a run that moves an entry a link of either directory leads to leaves that link with no target"
    );
    assert_eq!(
        before.2, [true; 6],
        "premise: each link resolves ahead of the run"
    );
    assert_eq!(
        after, before,
        "a refused run renames no entry, and each link resolves as it did"
    );
}

#[test]
fn a_link_that_leads_nowhere_or_past_every_staging_entry_leaves_the_run_to_move() {
    let root = root("led-past");
    let state = state_in(&root);
    let store = store_in(&state);
    let other = root.join("other");
    directory(&other);
    file(&other.join("mappings.tmp"), b"abc");
    file(&state.join("mappings"), b"abc");
    file(&state.join("mappings.tmp"), b"abc");
    fs::hard_link(state.join("mappings.tmp"), other.join("twin")).unwrap();
    let links = [
        (state.join("gone"), PathBuf::from("absent")),
        (state.join("host.key"), other.join("mappings.tmp")),
        (
            state.join("assignment"),
            PathBuf::from("mappings.tmp/inner"),
        ),
        (state.join("looped"), PathBuf::from("looped")),
        (store.join("back"), PathBuf::from("../mappings")),
        (store.join("twin"), PathBuf::from("../../other/twin")),
    ];
    for (link, target) in &links {
        symlink(target, link).unwrap();
    }
    let resolved = || links.each_ref().map(|(link, _)| fs::metadata(link).is_ok());
    let before = resolved();
    let (ended, lines) = run(&state);
    let after = (resolved(), state.join("mappings.tmp.legacy").exists());
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        before,
        [false, true, false, false, true, true],
        "premise: the links that resolve ahead of the run"
    );
    assert_eq!(
        (ended, lines.len(), after),
        (Ok(1), 1, (before, true)),
        "a run that refuses over every link, or over one that resolved nowhere ahead of it, leaves the entry each start refuses over"
    );
}

#[test]
fn a_staged_watermark_beside_a_watermark_of_an_unread_version_moves_as_every_other_entry() {
    use crate::storage::store::{FileLog, LogReading, Watermark, WatermarkLog};
    use sha2::{Digest as _, Sha256};
    let _live = super::fixture::Live::enter();
    let unmarked = Watermark::default().encode().unwrap();
    let mut unread = unmarked.clone();
    unread[4..6].copy_from_slice(&4u16.to_be_bytes());
    let digest = Sha256::digest(&unread[..32]);
    unread[32..64].copy_from_slice(&digest);
    let rows = [
        ("bytes the sweep's proof refuses", &b"abc"[..]),
        ("a table with no mark", &unmarked[..]),
    ];
    for (case, staged) in rows {
        let root = root("unread-version");
        let state = state_in(&root);
        let store = store_in(&state);
        file(&store.join("watermark"), &unread);
        file(&store.join("watermark.tmp"), staged);
        let loaded = FileLog::new(store.join("watermark")).unwrap().load();
        let reading = loaded.err().map(|error| LogReading::of(&error));
        let (ended, _) = run(&state);
        let after = (
            names(&store),
            fs::read(store.join("watermark")).unwrap() == unread,
            fs::read(store.join("watermark.tmp.legacy")).ok().as_deref() == Some(staged),
        );
        fs::remove_dir_all(&root).unwrap();
        assert!(
            matches!(reading, Some(LogReading::Unread(_))),
            "{case}: premise: the build reads the watermark as one of a version it does not read: {reading:?}"
        );
        assert_eq!(
            (ended, after),
            (
                Ok(1),
                (
                    ["watermark", "watermark.tmp.legacy"]
                        .map(OsString::from)
                        .to_vec(),
                    true,
                    true
                )
            ),
            "{case}: (the run's end, (the store's names, the watermark keeps its bytes, the moved entry holds the stage's bytes))"
        );
    }
}
