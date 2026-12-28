//! Each test creates a scratch directory for `register_rows`.

use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::Path;

use super::register::{
    Files, REGISTER_BYTES, open_at, open_followed, register_rows, try_strict_json,
};
use super::test_support::{BUFFER_NO_ROOM, ROOM, no_room, padded, wide};
use crate::heap::{limited, refusals};
use crate::json::Text;
use crate::paths::tests::Scratch;

const ROW: &str = r#"{"id": "row"}"#;

fn register(scratch: &Scratch) -> std::path::PathBuf {
    let directory = scratch.0.join("intake");
    DirBuilder::new().mode(0o700).create(&directory).unwrap();
    directory
}

fn read(directory: &Path) -> (Files, Files, Vec<(String, String)>) {
    let mut refused = Vec::new();
    let read = register_rows(directory, &mut |record, reason| {
        refused.push((record.to_string(), reason.to_string()));
    });
    let (rows, exclusions) = read.expect("each read finds room");
    (rows, exclusions, refused)
}

fn stems(files: &Files) -> Vec<String> {
    files.iter().map(|(stem, _)| stem.to_string()).collect()
}

fn pairs(refused: &[(&str, &str)]) -> Vec<(String, String)> {
    refused
        .iter()
        .map(|(record, reason)| ((*record).to_owned(), (*reason).to_owned()))
        .collect()
}

const STRANGER: &str = "is no row or exclusion of the register";
const LINK: &str = "is a link; the register holds regular files";

#[test]
fn what_is_no_row_or_exclusion_is_refused() {
    let scratch = Scratch::new("register-strangers");
    let directory = register(&scratch);
    fs::write(directory.join("row.json"), ROW).unwrap();
    fs::write(directory.join("notes.txt"), ROW).unwrap();
    fs::write(directory.join(".json"), ROW).unwrap();
    fs::create_dir(directory.join("drafts")).unwrap();
    fs::write(directory.join("drafts/hidden.json"), ROW).unwrap();
    fs::create_dir_all(directory.join("exclusions/deeper")).unwrap();
    fs::write(directory.join("exclusions/kept.json"), ROW).unwrap();
    fs::write(directory.join("exclusions/README"), ROW).unwrap();
    let (rows, exclusions, refused) = read(&directory);
    assert_eq!(stems(&rows), ["row"]);
    assert_eq!(stems(&exclusions), ["kept"]);
    assert_eq!(
        refused,
        pairs(&[
            (".json", STRANGER),
            ("notes.txt", STRANGER),
            ("drafts", STRANGER),
            ("exclusions/README", STRANGER),
            ("exclusions/deeper", STRANGER),
        ])
    );
}

#[test]
fn a_link_or_a_special_file_is_refused() {
    let scratch = Scratch::new("register-links");
    let directory = register(&scratch);
    fs::write(scratch.0.join("outside.json"), ROW).unwrap();
    symlink("../outside.json", directory.join("linked.json")).unwrap();
    let fifo = std::ffi::CString::new(directory.join("pipe.json").to_str().unwrap()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that lives for the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    fs::create_dir(scratch.0.join("elsewhere")).unwrap();
    fs::write(scratch.0.join("elsewhere/kept.json"), ROW).unwrap();
    symlink("../elsewhere", directory.join("exclusions")).unwrap();
    let (rows, exclusions, refused) = read(&directory);
    assert!(rows.is_empty() && exclusions.is_empty());
    assert_eq!(
        refused,
        pairs(&[
            ("exclusions", LINK),
            ("linked.json", LINK),
            ("pipe.json", STRANGER),
        ])
    );
}

#[test]
fn a_register_or_exclusions_that_cannot_be_opened_or_listed_holds_nothing() {
    let scratch = Scratch::new("register-unopened");
    let (rows, exclusions, refused) = read(&scratch.0.join("absent"));
    assert!(rows.is_empty() && exclusions.is_empty());
    let [(record, reason)] = refused.as_slice() else {
        panic!("one refusal, not {refused:?}");
    };
    assert_eq!(record, ".");
    let unlisted = "the register directory cannot be listed: [Errno 2] No such file or directory: ";
    assert!(reason.starts_with(unlisted), "{reason}");

    let directory = register(&scratch);
    fs::write(directory.join("row.json"), ROW).unwrap();
    symlink("intake", scratch.0.join("alias")).unwrap();
    let (rows, exclusions, refused) = read(&scratch.0.join("alias"));
    assert!(rows.is_empty() && exclusions.is_empty());
    assert_eq!(refused, pairs(&[(".", LINK)]));

    fs::write(scratch.0.join("file"), ROW).unwrap();
    let (rows, _, refused) = read(&scratch.0.join("file"));
    assert!(rows.is_empty());
    assert!(
        refused[0].1.contains("[Errno 20] Not a directory"),
        "{refused:?}"
    );

    let (rows, exclusions, refused) = read(&directory);
    assert_eq!(stems(&rows), ["row"]);
    assert!(exclusions.is_empty() && refused.is_empty(), "{refused:?}");
}

#[test]
fn a_register_file_over_its_byte_bound_is_refused() {
    let scratch = Scratch::new("register-bound");
    let directory = register(&scratch);
    let frame = r#"{"k": ""}"#.len();
    let filled = |bytes: usize| format!(r#"{{"k": "{}"}}"#, "x".repeat(bytes - frame));
    let bound = usize::try_from(REGISTER_BYTES).unwrap();
    assert_eq!(bound, 1 << 20);
    fs::write(directory.join("at.json"), filled(bound)).unwrap();
    fs::write(directory.join("over.json"), filled(bound + 1)).unwrap();
    let (rows, _, refused) = read(&directory);
    assert_eq!(stems(&rows), ["at"]);
    assert_eq!(
        refused,
        pairs(&[(
            "over",
            "over.json is no JSON object: it holds more than 1048576 bytes"
        )])
    );
}

#[test]
fn a_file_that_is_no_strict_json_object_is_refused() {
    let scratch = Scratch::new("register-strict");
    let directory = register(&scratch);
    let nested = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
    let files = [
        ("array", "[]".to_owned()),
        ("constant", r#"{"k": NaN}"#.to_owned()),
        ("deep", format!(r#"{{"k": {}}}"#, nested(256))),
        ("digits", r#"{"k": 0.10000000000000001}"#.to_owned()),
        ("level", format!(r#"{{"k": {}}}"#, nested(255))),
        ("range", r#"{"k": 1e999}"#.to_owned()),
        ("repeat", r#"{"o": {"k": 1, "j": 2, "k": 3}}"#.to_owned()),
    ];
    for (stem, text) in &files {
        fs::write(directory.join(format!("{stem}.json")), text).unwrap();
    }
    fs::write(directory.join("bytes.json"), b"{\"k\": \"\xff\"}").unwrap();
    let (rows, _, refused) = read(&directory);
    assert_eq!(stems(&rows), ["digits", "level"]);
    assert_eq!(
        refused,
        pairs(&[
            ("array", "array.json is no JSON object"),
            (
                "bytes",
                "bytes.json is no JSON object: invalid utf-8 sequence of 1 bytes from index 7"
            ),
            (
                "constant",
                "constant.json is no JSON object: holds NaN, which is no JSON value"
            ),
            (
                "deep",
                "deep.json is no JSON object: it nests deeper than 256 levels"
            ),
            (
                "range",
                "range.json is no JSON object: holds 1e999, which is no finite number"
            ),
            (
                "repeat",
                "repeat.json is no JSON object: repeats the member 'k'"
            ),
        ])
    );
}

#[test]
fn the_strict_read_refuses_the_first_fault_in_the_text_s_order() {
    let refusal = |text: &str| {
        let read = try_strict_json(text).expect("the read finds room");
        read.expect_err(text)
    };
    assert_eq!(
        refusal(r#"[{"k": 1, "k": 2}, NaN]"#),
        "repeats the member 'k'"
    );
    assert_eq!(
        refusal(r#"{"k": 1, "k": -Infinity}"#),
        "holds -Infinity, which is no JSON value"
    );
    assert_eq!(
        refusal("[Infinity, 1E400]"),
        "holds Infinity, which is no JSON value"
    );
    assert_eq!(
        refusal("[-1.5E400, NaN]"),
        "holds -1.5E400, which is no finite number"
    );
    assert_eq!(
        refusal(r#"{"it's": 1, "it's": 2}"#),
        r#"repeats the member "it's""#
    );
    assert!(matches!(try_strict_json("[1e-999, -0.0, 1E2]"), Ok(Ok(_))));
}

/// A valid row whose parse finds no room is a fault of the scan and no refused entry: under
/// the thread's limit the reader is refused the one reservation of the row's wide array, the
/// scan ends with the crash that names the entry and that reservation, and the sink receives
/// nothing for it, in the register and in its exclusions alike. With the limit lifted the same
/// file is a row. The control is a file that is no JSON ahead of its wide array: it is refused
/// as no JSON object under the limit, on no refused request, and without it. The scan's fault
/// carries the mark of a refused reservation (`Fault::found_no_room`), which a reader that
/// builds its crash with no mark fails.
#[test]
fn an_entry_whose_parse_finds_no_room_is_a_fault_of_the_scan_and_no_refused_entry() {
    let row = |first: &str| format!(r#"{{"id": "wide", "samples": {}}}"#, wide(first, "0"));
    let scan = |directory: &Path| {
        let mut refused = Vec::new();
        let read = register_rows(directory, &mut |record, reason| {
            refused.push((record.to_string(), reason.to_string()));
        });
        let stems = read.map(|(rows, exclusions)| (stems(&rows), stems(&exclusions)));
        let stems = stems.map_err(|fault| (fault.to_string(), fault.found_no_room()));
        (stems, refused)
    };
    let fault = |entry: &str| {
        let room = no_room(&row("0"));
        let crash = format!("Crash: unreadable register entry {entry}: {room}");
        Err((crash, true))
    };
    let wide_stem = || vec!["wide".to_owned()];

    let scratch = Scratch::new("register-no-room");
    let directory = register(&scratch);
    fs::write(directory.join("wide.json"), row("0")).unwrap();
    let under = refusals(|| limited(ROOM, || scan(&directory)));
    assert_eq!(under, ((fault("wide.json"), Vec::new()), 1));
    assert_eq!(
        scan(&directory),
        (Ok((wide_stem(), Vec::new())), Vec::new())
    );

    fs::write(directory.join("wide.json"), row("NaN")).unwrap();
    let no_json = pairs(&[(
        "wide",
        "wide.json is no JSON object: holds NaN, which is no JSON value",
    )]);
    let refused = (Ok((Vec::new(), Vec::new())), no_json);
    assert_eq!(
        refusals(|| limited(ROOM, || scan(&directory))),
        (refused.clone(), 0)
    );
    assert_eq!(scan(&directory), refused);

    let scratch = Scratch::new("register-no-room-exclusion");
    let directory = register(&scratch);
    fs::create_dir(directory.join("exclusions")).unwrap();
    fs::write(directory.join("exclusions/wide.json"), row("0")).unwrap();
    let under = refusals(|| limited(ROOM, || scan(&directory)));
    assert_eq!(under, ((fault("exclusions/wide.json"), Vec::new()), 1));
    assert_eq!(
        scan(&directory),
        (Ok((Vec::new(), wide_stem())), Vec::new())
    );
}

/// A valid row that the read buffer finds no room for is a fault of the scan and no refused
/// entry: the row stands under the register's byte bound with spaces behind it up to twice
/// the thread's limit, so the buffer is refused the one reservation that would take it past
/// the limit, ahead of any parse. The scan ends with the crash that names the entry and that
/// reservation, and the sink receives nothing; with the limit lifted the same file is a row.
/// A reader that words the refused reservation as the entry's own fault refuses the row as no
/// JSON object and ends the scan well. The scan's fault carries the mark of a refused
/// reservation, which a reader that builds its crash with no mark fails.
#[test]
fn an_entry_whose_read_buffer_finds_no_room_is_a_fault_of_the_scan_and_no_refused_entry() {
    let scratch = Scratch::new("register-buffer-no-room");
    let directory = register(&scratch);
    let row = padded(r#"{"id": "wide"}"#);
    assert!(u64::try_from(row.len()).is_ok_and(|bytes| bytes < REGISTER_BYTES));
    fs::write(directory.join("wide.json"), row).unwrap();
    let scan = || {
        let mut refused = Vec::new();
        let read = register_rows(&directory, &mut |record, reason| {
            refused.push((record.to_string(), reason.to_string()));
        });
        let rows = read.map(|(rows, _)| stems(&rows));
        let rows = rows.map_err(|fault| (fault.to_string(), fault.found_no_room()));
        (rows, refused)
    };
    let fault = format!("Crash: unreadable register entry wide.json: {BUFFER_NO_ROOM}");
    let under = refusals(|| limited(ROOM, scan));
    assert_eq!(under, ((Err((fault, true)), Vec::new()), 1));
    assert_eq!(scan(), (Ok(vec!["wide".to_owned()]), Vec::new()));
}

/// A directory whose listing finds no room for its names is a fault of the scan and no
/// refused directory. The directory holds one row more than the list of their names holds
/// within the thread's limit, and the list grows by doubling, so it is refused the one
/// reservation that would take it past the limit. The scan ends with the crash that names the
/// directory and the room for one more name, and the sink receives nothing, for the register
/// and for its exclusions alike; with the limit lifted each row is read. A listing that words
/// the refused reservation as its own failure refuses the directory, ends the scan well and
/// gives no row. The scan's fault carries the mark of a refused reservation, which a listing
/// that builds its crash with no mark fails.
///
/// The control is a register that cannot be read for another cause, a name at which no entry
/// stands: under the same limit it is the refusal under `.` that it is without one, on no
/// refused request.
#[test]
fn a_directory_whose_listing_finds_no_room_is_a_fault_of_the_scan_and_no_refused_directory() {
    use std::ffi::CString;
    const LIMIT: usize = 1 << 12;
    let count = LIMIT / size_of::<CString>() + 1;
    let fill = |directory: &Path| {
        for at in 0..count {
            fs::write(directory.join(format!("r{at}.json")), ROW).unwrap();
        }
    };
    let scan = |directory: &Path| {
        let mut refused = Vec::new();
        let read = register_rows(directory, &mut |record, reason| {
            refused.push((record.to_string(), reason.to_string()));
        });
        let counts = read.map(|(rows, exclusions)| (rows.len(), exclusions.len()));
        let counts = counts.map_err(|fault| (fault.to_string(), fault.found_no_room()));
        (counts, refused)
    };
    let fault = |listed: &str| {
        let one = size_of::<CString>();
        let room = format!("{one} more bytes do not fit in memory");
        let crash = format!("Crash: unreadable register directory {listed}: {room}");
        Err((crash, true))
    };

    let scratch = Scratch::new("register-listing-no-room");
    let absent = scratch.0.join("absent");
    let unlisted = "the register directory cannot be listed: [Errno 2] No such file or directory: ";
    for ((read, refused), requests) in [
        refusals(|| limited(LIMIT, || scan(&absent))),
        (scan(&absent), 0),
    ] {
        assert_eq!((read, requests), (Ok((0, 0)), 0));
        let [(record, reason)] = refused.as_slice() else {
            panic!("one refusal, not {refused:?}");
        };
        assert_eq!(record, ".");
        assert!(reason.starts_with(unlisted), "{reason}");
    }

    let directory = register(&scratch);
    fill(&directory);
    let under = refusals(|| limited(LIMIT, || scan(&directory)));
    assert_eq!(under, ((fault("."), Vec::new()), 1));
    assert_eq!(scan(&directory), (Ok((count, 0)), Vec::new()));

    let scratch = Scratch::new("register-listing-no-room-exclusions");
    let directory = register(&scratch);
    fs::create_dir(directory.join("exclusions")).unwrap();
    fill(&directory.join("exclusions"));
    let under = refusals(|| limited(LIMIT, || scan(&directory)));
    assert_eq!(under, ((fault("exclusions"), Vec::new()), 1));
    assert_eq!(scan(&directory), (Ok((0, count)), Vec::new()));
}

#[test]
fn the_read_goes_on_behind_an_entry_it_cannot_read() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let scratch = Scratch::new("register-unread");
    let directory = register(&scratch);
    fs::write(directory.join("first.json"), ROW).unwrap();
    fs::write(directory.join("second.json"), ROW).unwrap();
    fs::set_permissions(&directory, Permissions::from_mode(0o400)).unwrap();
    let (rows, _, refused) = read(&directory);
    fs::set_permissions(&directory, Permissions::from_mode(0o700)).unwrap();
    assert!(rows.is_empty());
    assert_eq!(
        refused,
        pairs(&[
            (
                "first.json",
                "cannot be read: [Errno 13] Permission denied: 'first.json'"
            ),
            (
                "second.json",
                "cannot be read: [Errno 13] Permission denied: 'second.json'"
            ),
        ])
    );

    fs::set_permissions(directory.join("first.json"), Permissions::from_mode(0o000)).unwrap();
    let (rows, _, refused) = read(&directory);
    assert_eq!(stems(&rows), ["second"]);
    assert_eq!(
        refused,
        pairs(&[(
            "first",
            "first.json is no JSON object: [Errno 13] Permission denied: 'first.json'"
        )])
    );
}

#[test]
fn each_entry_is_read_through_the_descriptor_of_the_directory_that_listed_it() {
    let scratch = Scratch::new("register-descriptor");
    let directory = register(&scratch);
    fs::write(directory.join("0.txt"), "").unwrap();
    fs::write(directory.join("row.json"), ROW).unwrap();
    fs::create_dir(directory.join("exclusions")).unwrap();
    fs::write(directory.join("exclusions/kept.json"), ROW).unwrap();
    let moved = scratch.0.join("moved");
    let mut refused = Vec::new();
    let read = register_rows(&directory, &mut |record: Text, _| {
        if refused.is_empty() {
            fs::rename(&directory, &moved).unwrap();
            fs::create_dir(&directory).unwrap();
            fs::write(directory.join("row.json"), r#"{"id": "planted"}"#).unwrap();
            fs::write(directory.join("other.json"), ROW).unwrap();
        }
        refused.push(record.to_string());
    });
    let (rows, exclusions) = read.expect("each read finds room");
    assert_eq!(refused, ["0.txt"]);
    assert_eq!(stems(&rows), ["row"]);
    let (_, row) = rows.iter().next().unwrap();
    assert_eq!(
        crate::json::line(&crate::json::Value::Object(row.clone())),
        ROW
    );
    assert_eq!(stems(&exclusions), ["kept"]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_read_leaves_no_descriptor_open() {
    let scratch = Scratch::new("register-descriptors");
    let directory = register(&scratch);
    fs::write(directory.join("row.json"), ROW).unwrap();
    fs::write(directory.join("broken.json"), "{").unwrap();
    fs::create_dir_all(directory.join("exclusions/deeper")).unwrap();
    fs::write(directory.join("exclusions/kept.json"), ROW).unwrap();
    symlink("row.json", directory.join("linked.json")).unwrap();
    let (rows, exclusions, refused) = read(&directory);
    assert_eq!((rows.len(), exclusions.len(), refused.len()), (1, 1, 3));
    assert_eq!(crate::paths::tests::held_beneath(&scratch.0), 0);
}

#[test]
fn an_open_with_a_flag_outside_the_admitted_set_is_refused_ahead_of_the_call() {
    let scratch = Scratch::new("register-flags");
    let directory = fs::File::open(&scratch.0).unwrap();
    let refused = [
        libc::O_CREAT,
        libc::O_CREAT | libc::O_DIRECTORY,
        libc::O_WRONLY,
        libc::O_TRUNC,
    ];
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let temporary = [libc::O_TMPFILE, libc::O_TMPFILE | libc::O_WRONLY];
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let temporary: [libc::c_int; 0] = [];
    for flags in refused.into_iter().chain(temporary) {
        let refused = open_at(Some(&directory), c"made", flags).unwrap_err();
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidInput,
            "{flags:#o}"
        );
        // An error of the system call carries the call's `errno`, and `EINVAL` has the kind
        // `InvalidInput` too.
        assert_eq!(refused.raw_os_error(), None, "{flags:#o}");
    }
    assert!(fs::symlink_metadata(scratch.0.join("made")).is_err());

    fs::write(scratch.0.join("made"), ROW).unwrap();
    fs::create_dir(scratch.0.join("held")).unwrap();
    assert!(open_at(Some(&directory), c"made", libc::O_NONBLOCK | libc::O_NOCTTY).is_ok());
    assert!(open_at(Some(&directory), c"held", libc::O_DIRECTORY).is_ok());
}

#[test]
fn a_followed_open_refuses_a_flag_outside_the_admitted_set_and_follows_a_link() {
    use std::ffi::CString;
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;

    let scratch = Scratch::new("register-followed");
    fs::write(scratch.0.join("made"), ROW).unwrap();
    symlink("made", scratch.0.join("alias")).unwrap();
    let directory = fs::File::open(&scratch.0).unwrap();
    for flags in [
        libc::O_CREAT,
        libc::O_WRONLY,
        libc::O_TRUNC,
        libc::O_NOFOLLOW,
    ] {
        let refused = open_followed(Some(&directory), c"alias", flags).unwrap_err();
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidInput,
            "{flags:#o}"
        );
        assert_eq!(refused.raw_os_error(), None, "{flags:#o}");
    }
    let unfollowed = open_at(Some(&directory), c"alias", libc::O_NONBLOCK).unwrap_err();
    assert_eq!(unfollowed.raw_os_error(), Some(libc::ELOOP));
    let whole = CString::new(scratch.0.join("alias").as_os_str().as_bytes()).unwrap();
    for parent in [Some(&directory), None] {
        let name = if parent.is_some() {
            c"alias"
        } else {
            whole.as_c_str()
        };
        let mut followed = open_followed(parent, name, libc::O_NONBLOCK).unwrap();
        let mut text = String::new();
        followed.read_to_string(&mut text).unwrap();
        assert_eq!(text, ROW);
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::fd::AsRawFd;

        let held = open_followed(None, &whole, libc::O_PATH).unwrap();
        // SAFETY: `held` keeps the descriptor open, and `fcntl` requires only the descriptor and
        // command for `F_GETFL`.
        let flags = unsafe { libc::fcntl(held.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0, "{}", std::io::Error::last_os_error());
        assert_ne!(flags & libc::O_PATH, 0);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_reopen_requires_a_procfs_directory_and_the_held_entry_s_numbers_at_its_entry() {
    use std::ffi::CString;
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    use super::register::{Unreopened, on_procfs, reopened, reopened_within};

    let scratch = Scratch::new("register-reopen");
    let path = scratch.0.join("made");
    fs::write(&path, ROW).unwrap();
    let whole = CString::new(path.as_os_str().as_bytes()).unwrap();
    let held = open_followed(None, &whole, libc::O_PATH).unwrap();
    let entry = held.metadata().unwrap();
    let words = |reopened: Result<fs::File, Unreopened>| match reopened {
        Err(Unreopened::Refused(words)) => words,
        other => panic!("{other:?} is no refusal"),
    };

    let absent = scratch.0.join("absent");
    assert_eq!(
        words(reopened_within(&absent, on_procfs, &held, &entry)),
        format!(
            "{} does not resolve, which the read needs",
            absent.display()
        )
    );
    let planted = scratch.0.join("planted");
    fs::create_dir(&planted).unwrap();
    assert_eq!(
        words(reopened_within(&planted, on_procfs, &held, &entry)),
        format!(
            "{} is no directory of a procfs, which the read needs",
            planted.display()
        )
    );
    match reopened_within(&planted, |_| Ok(true), &held, &entry) {
        Err(Unreopened::System(error)) => assert_eq!(error.raw_os_error(), Some(libc::ENOENT)),
        other => panic!("{other:?} is no system error"),
    }
    fs::write(planted.join(held.as_raw_fd().to_string()), ROW).unwrap();
    assert_eq!(
        words(reopened_within(&planted, |_| Ok(true), &held, &entry)),
        format!(
            "the entry of its descriptor in {} names another file",
            planted.display()
        )
    );

    let mut file = reopened(&held, &entry).unwrap();
    let found = file.metadata().unwrap();
    assert_eq!((found.dev(), found.ino()), (entry.dev(), entry.ino()));
    // SAFETY: `file` keeps the descriptor open, and `fcntl` requires only the descriptor and
    // command for `F_GETFL`.
    let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", std::io::Error::last_os_error());
    assert_ne!(flags & libc::O_NONBLOCK, 0);
    assert_eq!(flags & libc::O_PATH, 0);
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, ROW);
}
