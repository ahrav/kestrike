//! Each case builds its own process table and boot identity in a scratch directory and names both to the
//! read, so no case reads the host's `/proc`.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{CustodyError, boot_id, held_custody, held_custody_strict};
use crate::hardware_host::probe::{Reaped, alone, chosen, fill_table, finished};
use crate::hardware_host::within::{BESIDE, fifo, partner, released, returned_during};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::text::Text;

const BOOT: &str = "0123abcd-0000-4000-8000-00000000beef";

/// A well-formed boot identity other than [`BOOT`].
const OTHER: &str = "ffffffff-0000-4000-8000-00000000beef";

/// Writes `<proc>/<pid>/stat` with the state, the group and the start time at fields 3, 5 and 22.
fn stat(proc: &Path, pid: u32, command: &str, state: &str, pgid: u32, start: u64) {
    threaded(proc, &pid.to_string(), command, state, pgid, start, 0);
}

/// Writes `<proc>/<name>/stat` of the process `name` with the state, the group, the count of threads
/// and the start time at fields 3, 5, 20 and 22.
fn threaded(
    proc: &Path,
    name: &str,
    command: &str,
    state: &str,
    pgid: u32,
    start: u64,
    threads: u32,
) {
    let pid = name;
    let directory = proc.join(name);
    fs::create_dir_all(&directory).expect("the process directory is made");
    fs::write(
        directory.join("stat"),
        record(pid, command, state, pgid, start, threads),
    )
    .expect("the record is written");
}

fn record(pid: &str, command: &str, state: &str, pgid: u32, start: u64, threads: u32) -> String {
    let mut fields = vec![state.to_owned(), "1".to_owned(), pgid.to_string()];
    fields.extend(std::iter::repeat_n("0".to_owned(), 16));
    fields[17] = threads.to_string();
    fields.extend([start.to_string(), "0".to_owned(), "0".to_owned()]);
    format!("{pid} ({command}) {}\n", fields.join(" "))
}

const WHERE: &str = r#""profile": "p", "role": "r", "episode": "e", "custody": "c""#;

/// A tree with a process table of a live leader 100 and its zombie 101, a group 200 whose leader ended
/// and whose stopped member 201 lives, a group 300 of a zombie alone, a process 400 that reused the
/// number of a recorded member, a stopped process 501 that left group 500 for group 600, a process 500
/// that ended after the listing, whose directory holds no `stat`, and an entry `self` that links to
/// the live leader's directory; and markers of each state.
fn tree(scratch: &Scratch) {
    let proc = scratch.0.join("proc");
    stat(&proc, 100, "lead er)", "S", 100, 5000);
    stat(&proc, 101, "z", "Z", 100, 5001);
    stat(&proc, 201, "child", "T", 200, 7000);
    stat(&proc, 300, "z", "Z", 300, 8000);
    stat(&proc, 400, "new", "R", 400, 9999);
    stat(&proc, 501, "moved", "T", 600, 7100);
    fs::create_dir(proc.join("500")).expect("made");
    symlink("100", proc.join("self")).expect("linked");
    fs::write(proc.join("abc"), "").expect("made");
    let custody = scratch.0.join("custody");
    fs::create_dir_all(custody.join("m1-dir.json")).expect("made");
    let markers = [
        ("m1-unreadable", "nope".to_owned()),
        (
            "m2-durable",
            format!(r#"{{{WHERE}, "pgid": 100, "durable": 1}}"#),
        ),
        (
            "m3-badboot",
            format!(
                r#"{{{WHERE}, "pgid": 100, "boot": "{}"}}"#,
                BOOT.to_uppercase()
            ),
        ),
        (
            "m4-otherboot",
            format!(r#"{{{WHERE}, "pgid": 100, "boot": "{OTHER}"}}"#),
        ),
        (
            "m5-nullpgid",
            format!(r#"{{{WHERE}, "pgid": null, "boot": "{BOOT}"}}"#),
        ),
        (
            "m6-zeropgid",
            format!(r#"{{{WHERE}, "pgid": 0, "boot": "{BOOT}"}}"#),
        ),
        (
            "m7-badmembers",
            format!(r#"{{{WHERE}, "pgid": 100, "boot": "{BOOT}", "members": {{"x": 1}}}}"#),
        ),
        (
            "m8-held",
            format!(r#"{{{WHERE}, "pgid": 100, "boot": "{BOOT}", "members": {{"100": 5000}}}}"#),
        ),
        (
            "m8-nomember",
            format!(r#"{{"pgid": 100, "boot": "{BOOT}", "members": {{}}}}"#),
        ),
        (
            "m8-leaderended",
            format!(r#"{{{WHERE}, "pgid": 200, "boot": "{BOOT}", "members": {{"200": 6000}}}}"#),
        ),
        (
            "m9-zombies",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": {{"300": 8000}}}}"#),
        ),
        (
            "m9-reused",
            format!(r#"{{{WHERE}, "pgid": 400, "boot": "{BOOT}", "members": {{"400": 4000}}}}"#),
        ),
        ("m1-empty", "{}".to_owned()),
        ("m1-list", "[1]".to_owned()),
        (
            "m2-notdurable",
            format!(
                r#"{{{WHERE}, "pgid": 300, "durable": false, "boot": "{BOOT}", "members": {{}}}}"#
            ),
        ),
        (
            "m2-durableoldboot",
            format!(r#"{{{WHERE}, "pgid": null, "durable": true, "boot": "{OTHER}"}}"#),
        ),
        (
            "m4-otherbootnull",
            format!(r#"{{{WHERE}, "pgid": null, "boot": "{OTHER}"}}"#),
        ),
        (
            "m4-otherbootzero",
            format!(r#"{{{WHERE}, "pgid": 0, "boot": "{OTHER}"}}"#),
        ),
        (
            "m6-truepgid",
            format!(r#"{{{WHERE}, "pgid": true, "boot": "{BOOT}", "members": {{}}}}"#),
        ),
        (
            "m6-stringpgid",
            format!(r#"{{{WHERE}, "pgid": "4343", "boot": "{BOOT}", "members": {{}}}}"#),
        ),
        (
            "m7-absent",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}"}}"#),
        ),
        (
            "m7-string",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": "x"}}"#),
        ),
        (
            "m7-leadingzero",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": {{"0300": 8000}}}}"#),
        ),
        (
            "m7-zerostart",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": {{"300": 0}}}}"#),
        ),
        (
            "m7-truestart",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": {{"300": true}}}}"#),
        ),
        (
            "m7-floatstart",
            format!(r#"{{{WHERE}, "pgid": 300, "boot": "{BOOT}", "members": {{"300": 1.5}}}}"#),
        ),
        (
            "m8-moved",
            format!(r#"{{{WHERE}, "pgid": 500, "boot": "{BOOT}", "members": {{"501": 7100}}}}"#),
        ),
        (
            "m9-movedother",
            format!(r#"{{{WHERE}, "pgid": 500, "boot": "{BOOT}", "members": {{"501": 7101}}}}"#),
        ),
    ];
    for (name, body) in markers {
        fs::write(custody.join(format!("{name}.json")), body).expect("the marker is written");
    }
    fs::write(scratch.0.join("boot"), format!("{BOOT}\n")).expect("the boot identity is written");
}

fn left(custody: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(custody)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a UTF-8 name")
        })
        .collect();
    names.sort();
    names
}

/// `path` with `suffix` added to its text.
fn spelled(path: &Path, suffix: &str) -> PathBuf {
    let mut text = path.as_os_str().to_owned();
    text.push(suffix);
    PathBuf::from(text)
}

/// Each state gives its text, and only the markers of another boot (state 4, a null or zero `pgid`
/// included) and of a group no process of which holds memory (state 9) are removed: a group of
/// zombies alone, with members recorded or with none, a recorded member whose pid another process
/// reused, and a recorded member that left the group with another start time. A durable marker of
/// another boot holds. A group whose leader ended holds through its stopped descendant, and a stopped
/// recorded member that left for another group holds by its own start time, where the same member with
/// another start time is removed. An entry `self` of the process table is no process, though it reads
/// as the live leader. The custody directory spelled with `//./` names each marker by its pure path,
/// and the boot identity read through `<boot>/.` is the file's; the state-3 text names that spelling.
#[test]
fn a_marker_is_removed_in_states_four_and_nine_alone() {
    let scratch = Scratch::new("custody-states");
    tree(&scratch);
    let root = scratch.0.display().to_string();
    let held = held_custody(
        &spelled(&scratch.0.join("custody"), "//./"),
        &scratch.0.join("proc"),
        &spelled(&scratch.0.join("boot"), "/."),
    )
    .expect("the markers are judged");
    let judged = "the boot identity at ROOT/boot/. or the one the marker records is unreadable, so \
                  the marker is judged held";
    let expected = [
        "ROOT/custody/m1-dir.json (unreadable)".to_owned(),
        "ROOT/custody/m1-empty.json (unreadable)".to_owned(),
        "ROOT/custody/m1-list.json (unreadable)".to_owned(),
        "ROOT/custody/m1-unreadable.json (unreadable)".to_owned(),
        "p/r (episode e): c; remove ROOT/custody/m2-durable.json once the hazard is confirmed over"
            .to_owned(),
        "p/r (episode e): c; remove ROOT/custody/m2-durableoldboot.json once the hazard is confirmed \
         over"
            .to_owned(),
        format!("ROOT/custody/m3-badboot.json ({judged})"),
        "an unknown group of p/r (episode e): c; remove ROOT/custody/m5-nullpgid.json once its case is \
         contained"
            .to_owned(),
        "ROOT/custody/m6-stringpgid.json (unreadable process group '4343')".to_owned(),
        "ROOT/custody/m6-truepgid.json (unreadable process group True)".to_owned(),
        "ROOT/custody/m6-zeropgid.json (unreadable process group 0)".to_owned(),
        "ROOT/custody/m7-absent.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-badmembers.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-floatstart.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-leadingzero.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-string.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-truestart.json (unreadable members)".to_owned(),
        "ROOT/custody/m7-zerostart.json (unreadable members)".to_owned(),
        "process group 100 of p/r (episode e): c".to_owned(),
        "process group 200 of p/r (episode e): c".to_owned(),
        "process group 500 of p/r (episode e): c".to_owned(),
        "process group 100 of None/None (episode None): None; ROOT/custody/m8-nomember.json records no \
         member, so identify the group before containing it"
            .to_owned(),
    ]
    .map(|line| Text::from(line.replace("ROOT", &root)));
    assert_eq!(held, expected);
    assert_eq!(
        left(&scratch.0.join("custody")),
        [
            "m1-dir.json",
            "m1-empty.json",
            "m1-list.json",
            "m1-unreadable.json",
            "m2-durable.json",
            "m2-durableoldboot.json",
            "m3-badboot.json",
            "m5-nullpgid.json",
            "m6-stringpgid.json",
            "m6-truepgid.json",
            "m6-zeropgid.json",
            "m7-absent.json",
            "m7-badmembers.json",
            "m7-floatstart.json",
            "m7-leadingzero.json",
            "m7-string.json",
            "m7-truestart.json",
            "m7-zerostart.json",
            "m8-held.json",
            "m8-leaderended.json",
            "m8-moved.json",
            "m8-nomember.json",
        ]
    );
}

/// Without a readable boot identity every readable marker that is not durable holds with a text naming
/// the identity's path, and none is removed; the same tree with the identity removes seven.
#[test]
fn no_boot_identity_holds_every_marker() {
    let scratch = Scratch::new("custody-noboot");
    tree(&scratch);
    let root = scratch.0.display().to_string();
    let custody = scratch.0.join("custody");
    let held = held_custody(&custody, &scratch.0.join("proc"), &scratch.0.join("absent"))
        .expect("the markers are judged");
    let judged = |name: &str| {
        Text::from(format!(
            "{root}/custody/{name}.json (the boot identity at {root}/absent or the one the marker records \
             is unreadable, so the marker is judged held)"
        ))
    };
    let mut expected = ["m1-dir", "m1-empty", "m1-list", "m1-unreadable"]
        .map(|name| Text::from(format!("{root}/custody/{name}.json (unreadable)")))
        .to_vec();
    for name in ["m2-durable", "m2-durableoldboot"] {
        expected.push(Text::from(format!(
            "p/r (episode e): c; remove {root}/custody/{name}.json once the hazard is confirmed over"
        )));
    }
    expected.extend(
        [
            "m2-notdurable",
            "m3-badboot",
            "m4-otherboot",
            "m4-otherbootnull",
            "m4-otherbootzero",
            "m5-nullpgid",
            "m6-stringpgid",
            "m6-truepgid",
            "m6-zeropgid",
            "m7-absent",
            "m7-badmembers",
            "m7-floatstart",
            "m7-leadingzero",
            "m7-string",
            "m7-truestart",
            "m7-zerostart",
            "m8-held",
            "m8-leaderended",
            "m8-moved",
            "m8-nomember",
            "m9-movedother",
            "m9-reused",
            "m9-zombies",
        ]
        .map(judged),
    );
    assert_eq!(held, expected);
    assert_eq!(left(&custody).len(), 29);
    held_custody(&custody, &scratch.0.join("proc"), &scratch.0.join("boot"))
        .expect("the markers are judged");
    assert_eq!(left(&custody).len(), 22);
}

/// An absent custody directory, and one whose names hold no `.json`, give none.
#[test]
fn an_absent_directory_gives_none() {
    let scratch = Scratch::new("custody-absent");
    fs::write(scratch.0.join("boot"), BOOT).expect("written");
    fs::create_dir(scratch.0.join("proc")).expect("made");
    let judged = |directory: &Path| {
        held_custody(directory, &scratch.0.join("proc"), &scratch.0.join("boot")).expect("judged")
    };
    assert!(judged(&scratch.0.join("absent")).is_empty());
    fs::write(scratch.0.join("other.txt"), "nope").expect("written");
    assert!(judged(&scratch.0).is_empty());
    fs::write(scratch.0.join("x.json"), "nope").expect("written");
    assert_eq!(judged(&scratch.0).len(), 1);
}

/// The boot identity is the file's text stripped of whitespace when it is a lower-case UUID, and none
/// for an absent file or any other shape.
#[test]
fn the_boot_identity_is_a_lower_case_uuid() {
    let scratch = Scratch::new("custody-boot");
    let path = scratch.0.join("boot_id");
    assert_eq!(boot_id(&path), None);
    for (text, expected) in [
        (format!(" {BOOT}\r\n"), Some(BOOT)),
        (BOOT.to_uppercase(), None),
        (format!("{BOOT}x"), None),
        (BOOT.replace('-', "_"), None),
        (String::new(), None),
    ] {
        fs::write(&path, text).expect("written");
        assert_eq!(boot_id(&path), expected.map(Text::from));
    }
}

/// The command can contain arbitrary bytes; the fields identifying a live member must decode.
#[test]
fn a_stat_record_outside_utf8_ends_the_read() {
    let scratch = Scratch::new("custody-undecodable");
    let proc = scratch.0.join("proc");
    fs::create_dir_all(proc.join("101")).expect("made");
    fs::write(proc.join("101/stat"), b"101 (x) S 1 100 \xff").expect("written");
    let custody = scratch.0.join("custody");
    fs::create_dir(&custody).expect("made");
    fs::write(
        custody.join("m.json"),
        format!(r#"{{"pgid": 100, "boot": "{BOOT}", "members": {{}}}}"#),
    )
    .expect("written");
    fs::write(scratch.0.join("boot"), BOOT).expect("written");
    let judged = || held_custody(&custody, &proc, &scratch.0.join("boot"));
    assert!(
        matches!(judged(), Err(super::CustodyError::Undecodable(path)) if path == proc.join("101/stat"))
    );
    let mut member = record("101", "x", "S", 100, 5000, 1).into_bytes();
    member[5] = 0xff;
    fs::write(proc.join("101/stat"), member).expect("written");
    assert_eq!(judged().expect("judged").len(), 1);
}

#[test]
fn a_refused_listing_is_an_error_and_no_free_host() {
    let scratch = Scratch::new("custody-refused");
    fs::create_dir(scratch.0.join("proc")).expect("made");
    fs::write(scratch.0.join("boot"), BOOT).expect("written");
    let custody = scratch.0.join("custody");
    fs::create_dir(&custody).expect("made");
    fs::write(custody.join("m.json"), "nope").expect("written");
    let judged = || held_custody(&custody, &scratch.0.join("proc"), &scratch.0.join("boot"));
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o300)).expect("mode");
    if fs::read_dir(&custody).is_ok() {
        fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
        eprintln!("skipped: this process lists a directory of mode 0300, so no listing is refused");
        return;
    }
    let refused = judged();
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
    assert!(
        matches!(&refused, Err(CustodyError::Listing(error)) if error.raw_os_error() == Some(libc::EACCES)),
        "{refused:?}"
    );
    assert_eq!(judged().expect("judged").len(), 1);
}

#[test]
fn the_strict_scan_returns_an_error_where_the_plain_scan_gives_no_marker() {
    let scratch = Scratch::new("custody-strict");
    let (proc, boot) = (scratch.0.join("proc"), scratch.0.join("boot"));
    fs::create_dir(&proc).expect("made");
    fs::write(&boot, BOOT).expect("written");
    let custody = scratch.0.join("custody");
    fs::create_dir(&custody).expect("made");
    fs::write(custody.join("m.json"), "nope").expect("written");
    let strict = |directory: &Path| held_custody_strict(directory, &proc, &boot);
    let plain = |directory: &Path| held_custody(directory, &proc, &boot).expect("judged");
    let number = |judged: Result<Vec<Text>, CustodyError>| match judged {
        Err(CustodyError::Listing(error)) => error.raw_os_error(),
        other => panic!("the strict scan returns a listing error, not {other:?}"),
    };

    let absent = scratch.0.join("absent");
    assert_eq!(number(strict(&absent)), Some(libc::ENOENT));
    assert!(plain(&absent).is_empty());

    assert_eq!(number(strict(&boot)), Some(libc::ENOTDIR));
    assert!(plain(&boot).is_empty());

    assert_eq!(strict(&custody).expect("judged").len(), 1);

    fs::set_permissions(&custody, fs::Permissions::from_mode(0o300)).expect("mode");
    if fs::read_dir(&custody).is_ok() {
        fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
        eprintln!("skipped: this process lists a directory of mode 0300, so no listing is refused");
        return;
    }
    let refused = strict(&custody);
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
    assert_eq!(number(refused), Some(libc::EACCES));
}

/// A scratch tree of one current-boot marker `m.json` holding `marker` and a process table, judged
/// through [`held_custody`].
struct One {
    scratch: Scratch,
}

impl One {
    fn new(label: &str, marker: &str) -> Self {
        let scratch = Scratch::new(label);
        fs::create_dir(scratch.0.join("proc")).expect("made");
        fs::create_dir(scratch.0.join("custody")).expect("made");
        fs::write(scratch.0.join("boot"), BOOT).expect("written");
        fs::write(scratch.0.join("custody/m.json"), marker).expect("written");
        Self { scratch }
    }

    fn proc(&self) -> PathBuf {
        self.scratch.0.join("proc")
    }

    fn judged(&self) -> Result<Vec<Text>, super::CustodyError> {
        self.judged_through(&self.proc())
    }

    /// The judgment with the process table named by `proc`.
    fn judged_through(&self, proc: &Path) -> Result<Vec<Text>, super::CustodyError> {
        held_custody(
            &self.scratch.0.join("custody"),
            proc,
            &self.scratch.0.join("boot"),
        )
    }

    /// The text of the marker's path.
    fn marker(&self) -> String {
        self.scratch.0.join("custody/m.json").display().to_string()
    }

    fn stands(&self) -> bool {
        self.scratch.0.join("custody/m.json").exists()
    }
}

fn group(pgid: u32, members: &str) -> String {
    format!(r#"{{{WHERE}, "pgid": {pgid}, "boot": "{BOOT}", "members": {{{members}}}}}"#)
}

/// A leader that reads `Z` and has no listable `task` directory counts as ended, whatever thread count
/// field 20 of its record states: custody reads the task records and never that count. A marker whose
/// group holds only such a leader is removed, while the same leader in state `S` holds the marker.
#[test]
fn a_zombie_leader_with_no_task_records_counts_as_ended() {
    for (state, threads, held) in [("Z", 2, false), ("Z", 1, false), ("S", 2, true)] {
        let one = One::new("custody-threads", &group(300, r#""300": 8000"#));
        threaded(&one.proc(), "300", "z", state, 300, 8000, threads);
        let judged = one.judged().expect("judged");
        assert_eq!(!judged.is_empty(), held, "{state} with {threads} threads");
        assert_eq!(one.stands(), held, "{state} with {threads} threads");
    }
}

/// A leader that reads `Z` holds its marker while a task under its `task` directory reads a state
/// outside `Z` and `X`. Custody removes the marker when every task record reads `Z` or `X`.
#[test]
fn a_zombie_leader_holds_its_marker_while_one_of_its_task_records_runs() {
    for (task, held) in [("R", true), ("T", true), ("Z", false), ("X", false)] {
        let one = One::new("custody-tasks", &group(300, r#""300": 8000"#));
        threaded(&one.proc(), "300", "z", "Z", 300, 8000, 2);
        let directory = one.proc().join("300/task/301");
        fs::create_dir_all(&directory).expect("the task directory is made");
        fs::write(
            directory.join("stat"),
            record("301", "z", task, 300, 8000, 2),
        )
        .expect("the task record is written");
        let judged = one.judged().expect("judged");
        assert_eq!(!judged.is_empty(), held, "a task in {task}");
        assert_eq!(one.stands(), held, "a task in {task}");
    }
}

/// A marker with a null `pgid` names its nonempty text `release` as the condition of its removal,
/// and the case's containment where `release` is absent, empty or no text.
#[test]
fn a_marker_with_no_group_names_its_release_condition() {
    for (release, condition) in [
        (
            r#", "release": "no process that `c contain` started is left on the host""#,
            "no process that `c contain` started is left on the host",
        ),
        ("", "its case is contained"),
        (r#", "release": """#, "its case is contained"),
        (r#", "release": 7"#, "its case is contained"),
    ] {
        let marker = format!(r#"{{{WHERE}, "pgid": null, "boot": "{BOOT}"{release}}}"#);
        let one = One::new("custody-release", &marker);
        let judged = one.judged().expect("judged");
        let [line] = judged.as_slice() else {
            panic!("one held line, not {judged:?}")
        };
        let line = line.to_string();
        assert!(
            line.starts_with("an unknown group of p/r (episode e): c; remove "),
            "{line}"
        );
        assert!(line.ends_with(&format!(" once {condition}")), "{line}");
        assert!(one.stands(), "{release}");
    }
}

/// The line of a marker whose census could not decide: the group and its place, the marker, and the
/// read of `path` that failed with `errno`, as the standard library prints that error.
fn undecided(one: &One, pgid: u32, path: &Path, errno: i32) -> Text {
    Text::from(format!(
        "process group {pgid} of p/r (episode e): c; the census could not decide whether the group is \
         gone, so {} is judged held: {} cannot be read: {}",
        one.marker(),
        path.display(),
        io::Error::from_raw_os_error(errno)
    ))
}

/// A marker of the running boot whose one recorded member's `stat` record fails to read with an error
/// that is no absence, a directory at its name here, stays, and its line names the record and the
/// error: the member may live, so the group is not shown gone. A census that takes the failed read
/// for an ended process removes the marker. The second judgment finds the same member with a record
/// that reads, and the marker then holds by the group's ordinary line: a judgment that keeps a
/// marker undecided once a read of it failed gives the first line again.
#[test]
fn a_member_record_that_fails_with_no_absence_keeps_the_marker_and_names_the_read() {
    let one = One::new("custody-stat-error", &group(800, r#""800": 1"#));
    let record = one.proc().join("800/stat");
    fs::create_dir_all(&record).expect("made");
    let judged = one.judged().expect("judged");
    assert!(
        one.stands(),
        "the marker of a group whose member's record cannot be read is removed"
    );
    assert_eq!(judged, [undecided(&one, 800, &record, libc::EISDIR)]);
    fs::remove_dir(&record).expect("removed");
    stat(&one.proc(), 800, "live", "S", 800, 1);
    let judged = one.judged().expect("judged");
    assert_eq!(
        judged,
        [Text::from("process group 800 of p/r (episode e): c")],
        "the member's record reads at the second judgment"
    );
    assert!(
        one.stands(),
        "the marker of a live member is removed at the second judgment"
    );
}

/// The census keeps the error of a recorded member's read where the scan of the group never makes
/// that read. The recorded leader 800 is gone. The recorded member 801 stands with its recorded
/// start time in another group, 900, its main thread reads `Z`, and a regular file stands at the
/// name of its task list, so whether one of its tasks runs cannot be read. The scan of group 800
/// reads 801's record, finds the other group and lists no task of it. The marker stays, and its line
/// names 801's task list and the error. With no entry at that name the same member has ended, and
/// the marker is removed.
///
/// The case rejects a census that throws away the error of a recorded member's read: its scan of
/// the group finds no member, and it removes the marker of a holder that may still run.
#[test]
fn a_recorded_member_of_another_group_whose_task_list_cannot_be_read_keeps_the_marker() {
    for listable in [false, true] {
        let one = One::new("custody-moved-unread", &group(800, r#""800": 1, "801": 2"#));
        threaded(&one.proc(), "801", "moved", "Z", 900, 2, 2);
        let tasks = one.proc().join("801/task");
        if !listable {
            fs::write(&tasks, "").expect("written");
        }
        let expected: &[Text] = if listable {
            &[]
        } else {
            &[undecided(&one, 800, &tasks, libc::ENOTDIR)]
        };
        assert_eq!(
            one.judged().expect("judged"),
            expected,
            "no task list {listable}"
        );
        assert_eq!(one.stands(), !listable, "no task list {listable}");
    }
}

/// Of two recorded members whose reads each fail at a path of its own, the line names the read of
/// the one that the marker records first. The recorded leader 800 is gone, and the recorded members
/// 801 and 802 each stand with their recorded start time in another group, with a main thread that
/// reads `Z` and a regular file at the name of the task list, so the scan of group 800 makes neither
/// read. The marker records them in one order and in the other.
///
/// The case rejects a census that keeps the error of the last recorded member in the place of the
/// first, and one that throws both away and removes the marker.
#[test]
fn the_first_recorded_member_whose_read_fails_is_the_one_the_line_names() {
    for (members, first) in [
        (r#""800": 1, "801": 2, "802": 3"#, "801"),
        (r#""800": 1, "802": 3, "801": 2"#, "802"),
    ] {
        let one = One::new("custody-first-unread", &group(800, members));
        threaded(&one.proc(), "801", "moved", "Z", 900, 2, 2);
        threaded(&one.proc(), "802", "moved", "Z", 901, 3, 2);
        for member in ["801", "802"] {
            fs::write(one.proc().join(member).join("task"), "").expect("written");
        }
        let tasks = one.proc().join(first).join("task");
        assert_eq!(
            one.judged().expect("judged"),
            [undecided(&one, 800, &tasks, libc::ENOTDIR)],
            "{first} is recorded first"
        );
        assert!(one.stands(), "{first} is recorded first");
    }
}

/// A recorded member whose main thread has ended holds the marker where one of its tasks is shown
/// outside `Z` and `X`, on whichever side of a task whose record cannot be read the listing gives
/// it. The member has the tasks 301 and 302: a directory stands at the record of one and the other
/// runs, in both assignments, so whatever order the listing has, one assignment lists the record
/// that cannot be read first. Each marker holds by the group's ordinary line. In the control the
/// other task reads `Z`, so no task is shown alive: the census could not decide, and the line names
/// the record that cannot be read.
///
/// The case rejects a read that ends at the first task's record it cannot read: it takes a process
/// whose running task is listed behind that record for one it cannot decide.
#[test]
fn a_running_task_holds_the_marker_on_either_side_of_a_task_record_that_cannot_be_read() {
    for (unread, other) in [("301", "302"), ("302", "301")] {
        for (state, lives) in [("R", true), ("Z", false)] {
            let one = One::new("custody-task-order", &group(300, r#""300": 8000"#));
            threaded(&one.proc(), "300", "z", "Z", 300, 8000, 3);
            let barred = one.proc().join(format!("300/task/{unread}/stat"));
            fs::create_dir_all(&barred).expect("made");
            let directory = one.proc().join(format!("300/task/{other}"));
            fs::create_dir_all(&directory).expect("the task directory is made");
            let task = record(other, "z", state, 300, 8000, 3);
            fs::write(directory.join("stat"), task).expect("the task record is written");
            let expected = if lives {
                Text::from("process group 300 of p/r (episode e): c")
            } else {
                undecided(&one, 300, &barred, libc::EISDIR)
            };
            let told = format!("{unread} cannot be read and {other} reads {state}");
            assert_eq!(one.judged().expect("judged"), [expected], "{told}");
            assert!(one.stands(), "{told}");
        }
    }
}

/// A recorded member whose main thread has ended and whose `task` entry cannot be listed, a regular
/// file at its name here, keeps the marker, and the line names the task list and the error: another
/// task of the process may run. The same leader with no `task` entry counts as ended.
#[test]
fn a_task_list_that_fails_with_no_absence_keeps_the_marker_and_names_the_read() {
    let one = One::new("custody-task-error", &group(300, r#""300": 8000"#));
    threaded(&one.proc(), "300", "z", "Z", 300, 8000, 2);
    let tasks = one.proc().join("300/task");
    fs::write(&tasks, "").expect("written");
    let judged = one.judged().expect("judged");
    assert!(
        one.stands(),
        "the marker of a group whose member's task list cannot be read is removed"
    );
    assert_eq!(judged, [undecided(&one, 300, &tasks, libc::ENOTDIR)]);
}

/// A task's record that fails to read with an error that is no absence, a directory at its name
/// beneath a main thread that has ended, keeps the marker as the task list does.
#[test]
fn a_task_record_that_fails_with_no_absence_keeps_the_marker_and_names_the_read() {
    let one = One::new("custody-task-record-error", &group(300, r#""300": 8000"#));
    threaded(&one.proc(), "300", "z", "Z", 300, 8000, 2);
    let record = one.proc().join("300/task/301/stat");
    fs::create_dir_all(&record).expect("made");
    let judged = one.judged().expect("judged");
    assert!(one.stands(), "the marker is removed");
    assert_eq!(judged, [undecided(&one, 300, &record, libc::EISDIR)]);
}

/// The twins of the three cases above keep their judgment, and each marker is removed: a recorded
/// member with no entry in the table, one whose entry holds no `stat` record, one whose pid another
/// process took, by its start time, and a leader that has ended with no `task` entry.
#[test]
fn an_absent_member_and_a_member_of_another_start_time_are_gone() {
    for twin in [
        "no entry",
        "no record",
        "another start time",
        "no task list",
    ] {
        let one = One::new("custody-twins", &group(800, r#""800": 1"#));
        match twin {
            "no entry" => {}
            "no record" => fs::create_dir(one.proc().join("800")).expect("made"),
            "another start time" => stat(&one.proc(), 800, "new", "S", 800, 2),
            _ => stat(&one.proc(), 800, "z", "Z", 800, 1),
        }
        assert!(one.judged().expect("judged").is_empty(), "{twin}");
        assert!(!one.stands(), "{twin}");
    }
}

/// A recorded member that is shown alive holds the marker by the group's own line, whatever else did
/// not read: with members 800 and 801, a directory at 800's `stat` and a live 801 of its start time
/// that left for group 900, the marker holds through 801. Without 801's record the census could not
/// decide, and the line names 800's record.
#[test]
fn a_recorded_member_shown_alive_holds_the_marker_beside_a_record_that_did_not_read() {
    for later in [true, false] {
        let one = One::new("custody-member-error", &group(800, r#""800": 1, "801": 2"#));
        let record = one.proc().join("800/stat");
        fs::create_dir_all(&record).expect("made");
        if later {
            stat(&one.proc(), 801, "moved", "S", 900, 2);
        }
        let expected = if later {
            Text::from("process group 800 of p/r (episode e): c")
        } else {
            undecided(&one, 800, &record, libc::EISDIR)
        };
        assert_eq!(
            one.judged().expect("judged"),
            [expected],
            "801 lives {later}"
        );
        assert!(one.stands(), "801 lives {later}");
    }
}

/// Where the group of a process cannot be read, that process can be a member: the recorded member
/// 800 is gone, and a directory stands at the `stat` of the table's entry 900, so the census could
/// not decide and the marker stays. With entry 900 readable in another group the marker is removed.
#[test]
fn a_process_whose_group_cannot_be_read_leaves_the_judgment_undecided() {
    for readable in [false, true] {
        let one = One::new("custody-group-error", &group(800, r#""800": 1"#));
        let record = one.proc().join("900/stat");
        if readable {
            stat(&one.proc(), 900, "other", "S", 900, 3);
        } else {
            fs::create_dir_all(&record).expect("made");
        }
        let expected: &[Text] = if readable {
            &[]
        } else {
            &[undecided(&one, 800, &record, libc::EISDIR)]
        };
        assert_eq!(
            one.judged().expect("judged"),
            expected,
            "readable {readable}"
        );
        assert_eq!(one.stands(), !readable, "readable {readable}");
    }
}

/// A marker whose census could not decide does not end the judging of the markers behind it: behind
/// `m.json`, whose member's record is a directory, the marker `n.json` of another boot is removed and
/// `o.json` holds by its live recorded member.
#[test]
fn a_marker_whose_census_could_not_decide_leaves_the_markers_behind_it_judged() {
    let one = One::new("custody-behind", &group(800, r#""800": 1"#));
    let record = one.proc().join("800/stat");
    fs::create_dir_all(&record).expect("made");
    stat(&one.proc(), 700, "live", "S", 700, 4);
    let custody = one.scratch.0.join("custody");
    let other = format!(r#"{{{WHERE}, "pgid": 800, "boot": "{OTHER}"}}"#);
    fs::write(custody.join("n.json"), other).expect("written");
    fs::write(custody.join("o.json"), group(700, r#""700": 4"#)).expect("written");
    let judged = one.judged().expect("judged");
    assert_eq!(left(&custody), ["m.json", "o.json"]);
    let live = Text::from("process group 700 of p/r (episode e): c");
    assert_eq!(judged, [undecided(&one, 800, &record, libc::EISDIR), live]);
}

/// A process-table entry named with a digit Unicode assigned after 13.0, U+11F51, is no process and
/// leaves the group empty, so the marker is removed; one named with the older digit U+0661 is the
/// process 1 and holds the marker.
#[test]
fn an_entry_name_takes_the_digits_of_unicode_13() {
    for (name, held) in [("\u{11f51}", false), ("\u{661}", true)] {
        let one = One::new("custody-digits", &group(900, ""));
        threaded(&one.proc(), name, "x", "S", 900, 1, 0);
        let judged = one.judged().expect("judged");
        assert_eq!(judged.len(), usize::from(held), "{name:?}");
        assert_eq!(one.stands(), held, "{name:?}");
    }
}

/// A process table that cannot be listed, and a live member's `stat` record whose group field reads as
/// no integer, end the read with an error and leave the marker; a table that lists and reads judges it.
#[test]
fn an_unreadable_process_table_ends_the_read() {
    let one = One::new("custody-processes", &group(100, ""));
    fs::remove_dir(one.proc()).expect("removed");
    assert!(matches!(
        one.judged(),
        Err(super::CustodyError::Processes(_))
    ));
    assert!(one.stands());
    fs::create_dir(one.proc()).expect("made");
    let record = format!("7 (x) S 1 x{}\n", " 0".repeat(19));
    fs::create_dir(one.proc().join("7")).expect("made");
    fs::write(one.proc().join("7/stat"), record).expect("written");
    assert!(matches!(
        one.judged(),
        Err(super::CustodyError::Number(field)) if field == "x"
    ));
    assert!(one.stands());
    stat(&one.proc(), 7, "x", "S", 100, 1);
    assert_eq!(one.judged().expect("judged").len(), 1);
}

/// A marker that would be removed holds as unreadable once a byte outside UTF-8 stands inside one of
/// its strings, and stays; a member key of 4,301 digits ends the read with an error and leaves the
/// marker.
#[test]
fn an_undecodable_marker_holds_and_an_overlong_member_key_ends_the_read() {
    let one = One::new("custody-marker-bytes", "");
    let marker = one.scratch.0.join("custody/m.json");
    let mut bytes = format!(r#"{{"pgid": 1, "boot": "{OTHER}", "note": ""#).into_bytes();
    bytes.extend_from_slice(b"\xff\"}");
    fs::write(&marker, bytes).expect("written");
    let judged = one.judged().expect("judged");
    assert_eq!(
        judged,
        [Text::from(format!("{} (unreadable)", marker.display()))]
    );
    assert!(one.stands());
    let key = format!("1{}", "0".repeat(4300));
    fs::write(&marker, group(100, &format!(r#""{key}": 1"#))).expect("written");
    assert!(matches!(
        one.judged(),
        Err(super::CustodyError::Number(digits)) if digits.to_str() == Some(key.as_str())
    ));
    assert!(one.stands());
}

/// A removal that fails is passed over and the read goes on: in a custody directory that refuses a
/// removal, the markers of states 4 and 9 stay and add no text, and the durable marker `z.json` that
/// sorts after both still gives its text; in the same directory open to writing both go and `z.json`
/// alone stays. A process with the capability to write any directory removes them anyway, so the case
/// holds for other processes alone.
#[test]
fn a_failed_removal_is_passed_over() {
    let one = One::new("custody-removal", &group(300, ""));
    let custody = one.scratch.0.join("custody");
    fs::write(
        custody.join("o.json"),
        format!(r#"{{"pgid": 1, "boot": "{OTHER}"}}"#),
    )
    .expect("written");
    fs::write(
        custody.join("z.json"),
        format!(r#"{{{WHERE}, "pgid": 100, "durable": 1}}"#),
    )
    .expect("written");
    let probe = one.scratch.0.join("custody/probe");
    fs::write(&probe, "").expect("written");
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o500)).expect("mode");
    match fs::remove_file(&probe) {
        Ok(()) => {
            fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
            eprintln!("skipped: this process removes from a directory of mode 0500");
            return;
        }
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
    }
    let refused = one.judged();
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("mode");
    fs::remove_file(&probe).expect("the probe is removed");
    let durable = Text::from(format!(
        "p/r (episode e): c; remove {}/custody/z.json once the hazard is confirmed over",
        one.scratch.0.display()
    ));
    assert_eq!(refused.expect("judged"), std::slice::from_ref(&durable));
    assert_eq!(left(&custody), ["m.json", "o.json", "z.json"]);
    assert_eq!(one.judged().expect("judged"), [durable]);
    assert_eq!(left(&custody), ["z.json"]);
}

/// A `pgid` string holding U+0378, a code point unassigned in Unicode, holds the marker with the code
/// point written as it stands inside the quoted value.
#[test]
fn an_unassigned_code_point_stands_in_the_text() {
    let one = One::new(
        "custody-unassigned",
        &format!(r#"{{"pgid": "\u0378", "boot": "{BOOT}", "members": {{}}}}"#),
    );
    let marker = one.scratch.0.join("custody/m.json");
    assert_eq!(
        one.judged().expect("judged"),
        [Text::from(format!(
            "{} (unreadable process group '\u{378}')",
            marker.display()
        ))]
    );
    assert!(one.stands());
}

/// Once no recorded member lives, the process whose pid is the group's number decides: a live one the
/// marker does not record reused the number and the marker is removed, though the absent recorded
/// member 701 has its start time, while the same process as a zombie beside a live member 702 leaves
/// the group leaderless and holds the marker. A recorded leader found by the scan alone, at the entry
/// `00100` with no entry `100`, holds the marker at its recorded start time and is removed at another.
#[test]
fn the_process_of_the_group_number_decides_once_the_recorded_members_are_gone() {
    let held = Text::from("process group 700 of p/r (episode e): c");
    for (state, expected) in [("S", vec![]), ("Z", vec![held])] {
        let one = One::new("custody-unrecorded", &group(700, r#""701": 5"#));
        stat(&one.proc(), 700, "lead", state, 700, 5);
        stat(&one.proc(), 702, "later", "S", 700, 6);
        let stands = !expected.is_empty();
        assert_eq!(one.judged().expect("judged"), expected, "{state}");
        assert_eq!(one.stands(), stands, "{state}");
    }
    let held = Text::from("process group 100 of p/r (episode e): c");
    for (start, expected) in [(5000, vec![held]), (5001, vec![])] {
        let one = One::new("custody-scanned-leader", &group(100, r#""100": 5000"#));
        threaded(&one.proc(), "00100", "lead", "S", 100, start, 0);
        let stands = !expected.is_empty();
        assert_eq!(one.judged().expect("judged"), expected, "{start}");
        assert_eq!(one.stands(), stands, "{start}");
    }
}

/// An entry named U+0661 is the process 1: as the only entry of the table, with no entry `1`, it is
/// the leader of group 1 that the marker records, so the marker holds at the recorded start time 7 and
/// is removed at the start time 8.
#[test]
fn an_older_digit_names_the_process_its_value_gives() {
    let held = Text::from("process group 1 of p/r (episode e): c");
    for (start, expected) in [(7, vec![held]), (8, vec![])] {
        let one = One::new("custody-digit-leader", &group(1, r#""1": 7"#));
        threaded(&one.proc(), "\u{661}", "x", "S", 1, start, 0);
        let stands = !expected.is_empty();
        assert_eq!(one.judged().expect("judged"), expected, "start {start}");
        assert_eq!(one.stands(), stands, "start {start}");
    }
}

/// Writes `<proc>/<name>/stat` with the state, the group and the start time text at fields 3, 5 and
/// 22, cut to its first `count` fields after the command.
fn counted(proc: &Path, name: &str, state: &str, pgid: &str, start: &str, count: usize) {
    let mut fields = vec![state.to_owned(), "1".to_owned(), pgid.to_owned()];
    fields.extend(std::iter::repeat_n("0".to_owned(), 16));
    fields.extend([start.to_owned(), "0".to_owned(), "0".to_owned()]);
    fields.truncate(count);
    fs::create_dir_all(proc.join(name)).expect("made");
    fs::write(
        proc.join(name).join("stat"),
        format!("{name} (x) {}\n", fields.join(" ")),
    )
    .expect("written");
}

/// A start time that reads as no integer ends the read in both reads of the process table, the read
/// of a recorded member 800 that left for group 801 and the scan of group 800 with no member recorded,
/// and leaves the marker. An entry named U+00B2, a digit that is no decimal, ends the read inside the
/// group, with the start time named first where that too reads as no integer, and is passed over
/// outside it, where the marker is removed.
#[test]
fn a_start_time_or_an_entry_name_that_reads_as_no_integer_ends_the_read() {
    for (members, pgid) in [(r#""800": 7"#, 801), ("", 800)] {
        let one = One::new("custody-start", &group(800, members));
        counted(&one.proc(), "800", "S", &pgid.to_string(), "x", 22);
        assert!(
            matches!(one.judged(), Err(super::CustodyError::Number(field)) if field == "x"),
            "members {members}"
        );
        assert!(one.stands(), "members {members}");
    }
    for (pgid, start, refused) in [
        (800, "7", Some("\u{b2}")),
        (800, "x", Some("x")),
        (801, "7", None),
    ] {
        let one = One::new("custody-name", &group(800, ""));
        counted(&one.proc(), "\u{b2}", "S", &pgid.to_string(), start, 22);
        match refused {
            Some(named) => {
                assert!(
                    matches!(one.judged(), Err(super::CustodyError::Number(field)) if field == named),
                    "group {pgid} start {start}"
                );
                assert!(one.stands());
            }
            None => {
                assert!(one.judged().expect("judged").is_empty());
                assert!(!one.stands());
            }
        }
    }
}

/// A group field and a start time in the Arabic-Indic digits U+0660 to U+0669 read as the numbers
/// Python's `int` gives them: the recorded member 800 lives at the start time 7 and holds the marker,
/// and with no member recorded, the scan of group 800 reads the group field and holds the marker.
#[test]
fn a_group_field_and_a_start_time_of_unicode_decimal_digits_read_as_their_numbers() {
    for (members, group_field) in [
        (r#""800": 7"#, "\u{668}\u{660}\u{661}"),
        ("", "\u{668}\u{660}\u{660}"),
    ] {
        let one = One::new("custody-unicode-fields", &group(800, members));
        counted(&one.proc(), "800", "S", group_field, "\u{667}", 22);
        let mut held = "process group 800 of p/r (episode e): c".to_owned();
        if members.is_empty() {
            held.push_str(&format!(
                "; {} records no member, so identify the group before containing it",
                one.marker()
            ));
        }
        assert_eq!(
            one.judged().expect("judged"),
            vec![Text::from(held)],
            "members {members}"
        );
        assert!(one.stands(), "members {members}");
    }
}

/// A `stat` record holds a live process from 20 fields after the command on, the start time at the
/// 20th: one of 20 fields in state `S` holds the marker and one of 19 fields leaves it removed, as one
/// of 20 fields in state `X`, a dead task, does. Each row runs through the read of a recorded member 800
/// that left for group 801 and through the scan of group 800 with no member recorded.
#[test]
fn a_record_counts_from_twenty_fields_in_a_live_state() {
    for (count, state, held) in [(20, "S", true), (19, "S", false), (20, "X", false)] {
        for (members, pgid) in [(r#""800": 7"#, 801), ("", 800)] {
            let one = One::new("custody-fields", &group(800, members));
            counted(&one.proc(), "800", state, &pgid.to_string(), "7", count);
            let mut expected = Vec::new();
            if held {
                let mut line = "process group 800 of p/r (episode e): c".to_owned();
                if members.is_empty() {
                    line.push_str(&format!(
                        "; {} records no member, so identify the group before containing it",
                        one.marker()
                    ));
                }
                expected.push(Text::from(line));
            }
            let row = format!("{count} fields in {state}, members {members}");
            assert_eq!(one.judged().expect("judged"), expected, "{row}");
            assert_eq!(one.stands(), held, "{row}");
        }
    }
}

/// The reader normalizes the process-table path before listing the directory or opening `800/stat`.
/// The kernel rejects both the directory listing and the attempt to open `800/stat` through the raw
/// 4,200-byte padded path, which exceeds the kernel's 4,096-byte limit.
#[test]
fn a_padded_process_table_reads_as_its_pure_form() {
    for (members, pgid) in [(r#""800": 7"#, 801), ("", 800)] {
        let one = One::new("custody-padded", &group(800, members));
        stat(&one.proc(), 800, "x", "S", pgid, 7);
        let mut raw = one.proc().into_os_string().into_string().expect("UTF-8");
        assert!(raw.len() < 4000, "the scratch path leaves room to pad");
        let pad = (4200 - raw.len()) / 2;
        raw.push_str(&"/.".repeat(pad));
        while raw.len() < 4200 {
            raw.push('/');
        }
        let raw = PathBuf::from(raw);
        let unlisted = fs::read_dir(&raw).expect_err("the raw spelling passes the limit");
        assert_eq!(unlisted.raw_os_error(), Some(libc::ENAMETOOLONG));
        let refused = File::open(raw.join("800/stat")).expect_err("the raw child passes the limit");
        assert_eq!(refused.raw_os_error(), Some(libc::ENAMETOOLONG));
        let mut line = "process group 800 of p/r (episode e): c".to_owned();
        if members.is_empty() {
            line.push_str(&format!(
                "; {} records no member, so identify the group before containing it",
                one.marker()
            ));
        }
        assert_eq!(
            one.judged_through(&raw).expect("judged"),
            [Text::from(line)],
            "members {members}"
        );
        assert!(one.stands(), "members {members}");
    }
}

/// An entry name of one code point names a process exactly where Python 3.9's `str.isdigit()` holds,
/// the Unicode 13.0 digits: every code point is swept and the ranges it admits equal those that
/// `/usr/bin/python3` 3.9.25 gives for `[c for c in range(0x110000) if chr(c).isdigit()]`, 778 code
/// points in 80 ranges.
#[test]
fn an_entry_name_digit_is_one_python_3_9_isdigit_takes() {
    #[rustfmt::skip]
    let python: &[(u32, u32)] = &[
        (0x30, 0x39), (0xb2, 0xb3), (0xb9, 0xb9), (0x660, 0x669), (0x6f0, 0x6f9), (0x7c0, 0x7c9),
        (0x966, 0x96f), (0x9e6, 0x9ef), (0xa66, 0xa6f), (0xae6, 0xaef), (0xb66, 0xb6f),
        (0xbe6, 0xbef), (0xc66, 0xc6f), (0xce6, 0xcef), (0xd66, 0xd6f), (0xde6, 0xdef),
        (0xe50, 0xe59), (0xed0, 0xed9), (0xf20, 0xf29), (0x1040, 0x1049), (0x1090, 0x1099),
        (0x1369, 0x1371), (0x17e0, 0x17e9), (0x1810, 0x1819), (0x1946, 0x194f), (0x19d0, 0x19da),
        (0x1a80, 0x1a89), (0x1a90, 0x1a99), (0x1b50, 0x1b59), (0x1bb0, 0x1bb9), (0x1c40, 0x1c49),
        (0x1c50, 0x1c59), (0x2070, 0x2070), (0x2074, 0x2079), (0x2080, 0x2089), (0x2460, 0x2468),
        (0x2474, 0x247c), (0x2488, 0x2490), (0x24ea, 0x24ea), (0x24f5, 0x24fd), (0x24ff, 0x24ff),
        (0x2776, 0x277e), (0x2780, 0x2788), (0x278a, 0x2792), (0xa620, 0xa629), (0xa8d0, 0xa8d9),
        (0xa900, 0xa909), (0xa9d0, 0xa9d9), (0xa9f0, 0xa9f9), (0xaa50, 0xaa59), (0xabf0, 0xabf9),
        (0xff10, 0xff19), (0x104a0, 0x104a9), (0x10a40, 0x10a43), (0x10d30, 0x10d39),
        (0x10e60, 0x10e68), (0x11052, 0x1105a), (0x11066, 0x1106f), (0x110f0, 0x110f9),
        (0x11136, 0x1113f), (0x111d0, 0x111d9), (0x112f0, 0x112f9), (0x11450, 0x11459),
        (0x114d0, 0x114d9), (0x11650, 0x11659), (0x116c0, 0x116c9), (0x11730, 0x11739),
        (0x118e0, 0x118e9), (0x11950, 0x11959), (0x11c50, 0x11c59), (0x11d50, 0x11d59),
        (0x11da0, 0x11da9), (0x16a60, 0x16a69), (0x16b50, 0x16b59), (0x1d7ce, 0x1d7ff),
        (0x1e140, 0x1e149), (0x1e2f0, 0x1e2f9), (0x1e950, 0x1e959), (0x1f100, 0x1f10a),
        (0x1fbf0, 0x1fbf9),
    ];
    let mut found: Vec<(u32, u32)> = Vec::new();
    for code in (0..=0x10_ffff_u32).filter(|&code| {
        char::from_u32(code).is_some_and(|c| super::is_pid_name(&Text::from(c.to_string())))
    }) {
        match found.last_mut() {
            Some((_, high)) if *high + 1 == code => *high = code,
            _ => found.push((code, code)),
        }
    }
    assert_eq!(found, python);
}

/// Runs in a child of [`the_read_needs_one_free_descriptor`] alone and returns at once in any other
/// run: it fills the descriptor table with `/dev/null` until an open fails with `EMFILE`, frees the
/// count of descriptors it is given, judges the tree it is given, frees the rest and writes the
/// outcome to `<tree>/outcome`.
#[test]
fn descriptor_probe() {
    let Some(tree) = chosen("hardware_host::custody::tests::descriptor_probe") else {
        return;
    };
    let free: usize = fs::read_to_string(tree.join("free"))
        .expect("a count of free descriptors")
        .parse()
        .expect("a count");
    let mut held = fill_table();
    held.truncate(held.len() - free);
    let judged = held_custody(
        &tree.join("custody"),
        &tree.join("proc"),
        &tree.join("boot"),
    );
    drop(held);
    let outcome = match judged {
        Ok(held) => format!("held {}", Text::join("|", &held)),
        Err(super::CustodyError::Listing(error)) => format!("listing {:?}", error.raw_os_error()),
        Err(other) => format!("other {other}"),
    };
    File::create_new(tree.join("outcome"))
        .and_then(|mut file| io::Write::write_all(&mut file, outcome.as_bytes()))
        .expect("the outcome is written");
    finished(&tree);
}

/// With one descriptor free the read holds a marker whose group 800 lives and records no member: the
/// listing of the process table is closed before the member's record is opened. Two free descriptors
/// hold it too, and none free ends the read at the listing of the custody directory with `EMFILE`,
/// which shows the table was filled to its last descriptor. The marker stands after each. Each judgment
/// runs in a child under a limit of 64 descriptors.
#[test]
fn the_read_needs_one_free_descriptor() {
    let listing = format!("listing {:?}", Some(libc::EMFILE));
    for (free, held) in [(0, false), (1, true), (2, true)] {
        let one = One::new("custody-descriptors", &group(800, ""));
        stat(&one.proc(), 800, "x", "S", 800, 7);
        fs::write(one.scratch.0.join("free"), free.to_string()).expect("written");
        alone(
            "hardware_host::custody::tests::descriptor_probe",
            &one.scratch.0,
            Some("ulimit -n 64"),
        );
        let expected = if held {
            format!(
                "held process group 800 of p/r (episode e): c; {} records no member, so identify the \
                 group before containing it",
                one.marker()
            )
        } else {
            listing.clone()
        };
        let outcome = fs::read_to_string(one.scratch.0.join("outcome")).expect("the child ran");
        assert_eq!(outcome, expected, "{free} free");
        assert!(one.stands(), "{free} free");
    }
}

/// With an empty `proc` path, the reader returns [`CustodyError::Processes`] before it opens the
/// boot identity or a marker. Two watches count the opens of the test process alone: one of the
/// scratch directory, which holds the boot identity, and one of the custody directory, which holds
/// the markers. Behind the refused read neither holds an entry.
/// The other-boot marker `a.json` sorts before the live group's `m.json`, and both stay. The control
/// uses an empty directory as `proc` with `m.json` as the one marker left, so each watch holds one
/// name of the test process's own: the reader finds zero processes, opens the boot identity and
/// the marker, and removes the marker.
#[test]
fn an_empty_process_table_path_ends_the_read_before_any_marker_is_judged() {
    let one = One::new("custody-empty-proc", &group(800, r#""800": 7"#));
    stat(&one.proc(), 800, "x", "S", 800, 7);
    let custody = one.scratch.0.join("custody");
    fs::write(
        custody.join("a.json"),
        format!(r#"{{"pgid": 1, "boot": "{OTHER}"}}"#),
    )
    .expect("written");
    let mut beside = Opens::own(&one.scratch.0);
    let mut markers = Opens::own(&custody);
    match one.judged_through(Path::new("")) {
        Err(CustodyError::Processes(error)) => {
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        other => panic!("an empty proc is refused: {other:?}"),
    }
    assert_eq!(beside.opened(), [""; 0], "the boot identity was opened");
    assert_eq!(markers.opened(), [""; 0], "a marker was opened");
    assert_eq!(left(&custody), ["a.json", "m.json"]);
    fs::remove_file(custody.join("a.json")).expect("removed");
    let vacant = one.scratch.0.join("vacant");
    fs::create_dir(&vacant).expect("made");
    assert!(one.judged_through(&vacant).expect("judged").is_empty());
    assert!(
        beside.opened().iter().any(|name| name == "boot"),
        "the control opens the boot identity"
    );
    assert!(
        markers.opened().iter().any(|name| name == "m.json"),
        "the control opens the marker"
    );
    assert_eq!(left(&custody), [""; 0]);
}

/// The process-table listing fixes which PIDs the reader checks for group membership. The table
/// lists the record of process 800 alone, a FIFO whose open releases a writer. The writer records a
/// live process 801 of group 800 and then writes a zombie record for 800, so the read finds the
/// group empty and removes the marker while the live record of 801 stands. With 801 recorded before
/// the process-table listing, the reader retains the marker.
#[test]
fn a_process_that_joins_the_group_behind_the_listing_is_not_read() {
    let one = One::new("custody-behind", &group(800, ""));
    let proc = one.proc();
    fs::create_dir(proc.join("800")).expect("made");
    let listed = proc.join("800/stat");
    fifo(&listed);
    let live = record("801", "late", "S", 800, 9, 0);
    let writer = Reaped(
        Command::new("/bin/sh")
            .args([
                "-c",
                r#"exec 3> "$1/800/stat" && mkdir "$1/801" && printf %s "$2" > "$1/801/stat" && printf %s "$3" >&3"#,
                "sh",
            ])
            .arg(&proc)
            .arg(&live)
            .arg(record("800", "x", "Z", 800, 7, 0))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the writer starts"),
    );
    let (custody, table, boot) = (
        one.scratch.0.join("custody"),
        proc.clone(),
        one.scratch.0.join("boot"),
    );
    let judged = released(
        "the read of a record that is a FIFO",
        move || held_custody(&custody, &table, &boot).map_err(|error| error.to_string()),
        || partner(&listed),
    );
    assert!(judged.expect("judged").is_empty());
    assert!(!one.stands());
    let later = fs::read_to_string(proc.join("801/stat")).expect("the later process is recorded");
    assert_eq!(later, live);
    drop(writer);

    let control = One::new("custody-behind", &group(800, ""));
    stat(&control.proc(), 800, "x", "Z", 800, 7);
    stat(&control.proc(), 801, "late", "S", 800, 9);
    assert_eq!(control.judged().expect("judged").len(), 1);
    assert!(control.stands());
}

/// A FIFO at a marker's name holds no census. The marker's open waits for no writer, and the
/// marker reads as one that cannot be read, which holds the host and stays. A read whose open
/// waits is released by a writer the case opens, and fails the case.
#[test]
fn a_fifo_at_a_marker_s_name_holds_the_host_as_unreadable_and_its_open_waits_for_no_writer() {
    let one = One::new("custody-marker-fifo", "");
    let marker = one.scratch.0.join("custody/m.json");
    fs::remove_file(&marker).expect("the marker's file goes");
    fifo(&marker);
    let (custody, table, boot) = (
        one.scratch.0.join("custody"),
        one.proc(),
        one.scratch.0.join("boot"),
    );
    let pipe = marker.clone();
    let judged = released(
        "the census beside a marker that is a FIFO with no writer",
        move || held_custody(&custody, &table, &boot).map_err(|error| error.to_string()),
        move || partner(&pipe),
    );
    assert_eq!(
        judged.expect("judged"),
        [Text::from(format!("{} (unreadable)", marker.display()))]
    );
    assert!(one.stands());
}

/// The census reads a marker within a bound of 1 MiB, and a longer marker reads as one that
/// cannot be read, which holds the host and stays. Each marker of the case is a whole record of a
/// durable marker with white space behind it, written as bytes, so a read to the file's end
/// takes the longer one for its record: the case fails there for the missing bound and not for
/// what the file holds. A marker of exactly the bound still reads as its record, which a bound
/// that refuses its own length fails.
///
/// A marker of twice the bound holds the read to its length, which no answer of the census
/// shows: the reads of that census return the bound and one byte of the marker to the thread,
/// with [`BESIDE`] for the boot identity. A read to the file's end that turns the marker down by
/// its length afterwards gives the same line and fails there.
#[test]
fn a_marker_is_read_within_its_bound_and_one_byte_past_it_holds_the_host_as_unreadable() {
    let bound = 1 << 20;
    let record = r#"{"pgid": null, "durable": true, "profile": "p", "role": "r", "episode": "e", "custody": "c"}"#;
    let judged = |length: usize| {
        let one = One::new("custody-marker-bound", "");
        let marker = one.scratch.0.join("custody/m.json");
        let mut bytes = record.as_bytes().to_vec();
        bytes.resize(length, b' ');
        crate::hit_gate::test_support::fitting(&marker, length);
        fs::write(&marker, bytes).expect("the marker is written");
        let (held, read) = returned_during(|| one.judged().expect("judged"));
        assert!(one.stands(), "{length}: the marker stays");
        (held, one.marker(), read)
    };
    let (held, marker, _) = judged(bound);
    let durable = format!("p/r (episode e): c; remove {marker} once the hazard is confirmed over");
    assert_eq!(held, [Text::from(durable)], "a marker of the bound");
    let (held, marker, _) = judged(bound + 1);
    assert_eq!(
        held,
        [Text::from(format!("{marker} (unreadable)"))],
        "a marker one byte past the bound"
    );
    let (held, marker, read) = judged(2 * bound);
    assert_eq!(
        held,
        [Text::from(format!("{marker} (unreadable)"))],
        "a marker of twice the bound"
    );
    if let Some(read) = read {
        let bound = u64::try_from(bound).expect("the bound fits 64 bits");
        assert!(
            bound < read && read <= bound + 1 + BESIDE,
            "the census's reads returned {read} bytes beside a marker of twice the bound"
        );
    }
}
