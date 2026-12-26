use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::{self, File, Permissions};
use std::io::{self, Seek};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::receipt::{
    JUDGED, KEPT_LIMIT, KEPT_READS, Kept, LISTING, LOCK, OPENED, READ_OPENS, Receipt, bytes_of,
    check, check_through, judged, seed, seed_with,
};
use crate::gameday::{FileId, Standing};
use crate::genmc::case::tests::socket_at;
use crate::host_stop::{Disk, Files};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;

const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const KEPT: (&str, &str) = ("adapted-lock\n", "a v1\nb v1\n");

fn kind_of(scratch: &Scratch, lock: &str, listing: &str) -> PathBuf {
    let kind = scratch.0.join("kestrike-kind");
    fs::create_dir(&kind).unwrap();
    fs::write(kind.join(LOCK), lock).unwrap();
    fs::write(kind.join(LISTING), listing).unwrap();
    kind
}

fn seed_of(kind: &Path) -> PathBuf {
    let mut name = kind.as_os_str().to_owned();
    name.push(".seed");
    PathBuf::from(name)
}

fn text(commit: &str, lock: &str, listing: &str) -> String {
    let (lock, listing) = (hexdigest(lock.as_bytes()), hexdigest(listing.as_bytes()));
    format!("seeded {commit}\n{lock}  {LOCK}\n{listing}  {LISTING}\n")
}

fn receipted(kind: &Path, text: &[u8]) {
    let seed = seed_of(kind);
    let _ = fs::remove_file(&seed);
    fs::write(&seed, text).unwrap();
    fs::set_permissions(&seed, Permissions::from_mode(0o644)).unwrap();
}

fn unreceipted(kind: &Path) -> String {
    format!(
        "{} is not the receipt of start-form.lock and closure.txt in {}",
        seed_of(kind).display(),
        kind.display()
    )
}

#[test]
fn check_passes_the_kind_s_two_files_beside_the_receipt_of_their_digests() {
    let scratch = Scratch::new("kind-receipt-passes");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let longer = format!("{COMMIT}{}", "0".repeat(24));
    for commit in [COMMIT, longer.as_str()] {
        receipted(&kind, text(commit, KEPT.0, KEPT.1).as_bytes());
        assert_eq!(check(&kind), Ok(()), "{commit}");
    }
    for mode in [0o600, 0o444, 0o400] {
        fs::set_permissions(seed_of(&kind), Permissions::from_mode(mode)).unwrap();
        assert_eq!(check(&kind), Ok(()), "{mode:o}");
    }
}

#[test]
fn check_refuses_a_receipt_whose_bytes_are_not_its_three_lines_for_the_two_files() {
    let scratch = Scratch::new("kind-receipt-bytes");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let long = format!("{COMMIT}{}", "0".repeat(24));
    let digest = hexdigest(KEPT.0.as_bytes());
    let rows: Vec<(&str, Vec<u8>)> = vec![
        (
            "the lock replaced",
            text(COMMIT, "other-lock\n", KEPT.1).into(),
        ),
        (
            "the listing replaced",
            text(COMMIT, KEPT.0, "a v1\nc v2\n").into(),
        ),
        (
            "both replaced",
            text(COMMIT, "other-lock\n", "a v1\nc v2\n").into(),
        ),
        ("a fourth line", format!("{own}\n").into()),
        ("no line end", own.trim_end().into()),
        (
            "an id of 39 digits",
            text(&COMMIT[1..], KEPT.0, KEPT.1).into(),
        ),
        (
            "an id of 41 digits",
            text(&format!("{COMMIT}0"), KEPT.0, KEPT.1).into(),
        ),
        (
            "an id of 63 digits",
            text(&long[1..], KEPT.0, KEPT.1).into(),
        ),
        (
            "an id of 65 digits",
            text(&format!("{long}0"), KEPT.0, KEPT.1).into(),
        ),
        (
            "an id in capitals",
            text(&COMMIT.to_uppercase(), KEPT.0, KEPT.1).into(),
        ),
        (
            "a first word in capitals",
            own.replacen("seeded", "SEEDED", 1).into(),
        ),
        (
            "a digest in capitals",
            own.replacen(&digest, &digest.to_uppercase(), 1).into(),
        ),
        ("a NUL behind its lines", format!("{own}\0").into()),
        (
            "a NUL in its first line",
            own.replacen("seeded ", "seeded \0", 1).into(),
        ),
        (
            "one space between a digest and its name",
            own.replacen("  ", " ", 1).into(),
        ),
        ("the two rows exchanged", {
            let lines: Vec<&str> = own.lines().collect();
            format!("{}\n{}\n{}\n", lines[0], lines[2], lines[1]).into()
        }),
        (
            "a carriage return at a line's end",
            own.replacen('\n', "\r\n", 1).into(),
        ),
        ("no byte", Vec::new()),
        ("bytes of no text", vec![0xff, 0xfe, b'\n']),
        (
            "its lines behind 4096 other bytes",
            format!("{}{own}", "x".repeat(4096)).into(),
        ),
    ];
    for (row, bytes) in rows {
        receipted(&kind, &bytes);
        assert_eq!(check(&kind), Err(unreceipted(&kind)), "{row}");
    }
    receipted(&kind, own.as_bytes());
    assert_eq!(check(&kind), Ok(()), "the receipt of the two files");
}

#[test]
fn check_refuses_a_receipt_with_a_second_name_or_a_write_bit_for_group_or_others() {
    let scratch = Scratch::new("kind-receipt-names");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let seed = seed_of(&kind);
    let shared = format!(
        "{} has a second name, or its group or others may write it",
        seed.display()
    );
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let alias = kind.join("alias");
    fs::hard_link(&seed, &alias).unwrap();
    assert_eq!(
        check(&kind),
        Err(shared.clone()),
        "a second name in the kind"
    );
    fs::remove_file(&alias).unwrap();
    assert_eq!(check(&kind), Ok(()), "the second name removed");
    for mode in [0o664, 0o646, 0o666, 0o620, 0o602] {
        fs::set_permissions(&seed, Permissions::from_mode(mode)).unwrap();
        assert_eq!(check(&kind), Err(shared.clone()), "{mode:o}");
    }
    receipted(&kind, b"no receipt\n");
    fs::set_permissions(&seed, Permissions::from_mode(0o664)).unwrap();
    assert_eq!(
        check(&kind),
        Err(shared),
        "the mode is judged ahead of the bytes"
    );
}

#[test]
fn check_refuses_an_entry_that_is_no_regular_file_at_each_of_its_three_names() {
    let scratch = Scratch::new("kind-receipt-entries");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let aside = scratch.0.join("aside");
    for (name, bytes) in [("receipt", own.as_str()), (LOCK, KEPT.0), (LISTING, KEPT.1)] {
        fs::create_dir_all(&aside).unwrap();
        fs::write(aside.join(name), bytes).unwrap();
    }
    let places = [
        (seed_of(&kind), aside.join("receipt")),
        (kind.join(LOCK), aside.join(LOCK)),
        (kind.join(LISTING), aside.join(LISTING)),
    ];
    for (place, copy) in &places {
        let no_file = Err(format!("{} is no regular file", place.display()));
        receipted(&kind, own.as_bytes());
        let kept = fs::read(copy).unwrap();
        fs::remove_file(place).unwrap();
        assert_eq!(check(&kind), no_file, "no entry");
        symlink(copy, place).unwrap();
        assert_eq!(check(&kind), no_file, "a link to a file of the same bytes");
        fs::remove_file(place).unwrap();
        symlink("nowhere", place).unwrap();
        assert_eq!(check(&kind), no_file, "a dangling link");
        fs::remove_file(place).unwrap();
        fs::create_dir(place).unwrap();
        assert_eq!(check(&kind), no_file, "a directory");
        fs::remove_dir(place).unwrap();
        let path = std::ffi::CString::new(place.to_str().unwrap()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o644) }, 0);
        assert_eq!(check(&kind), no_file, "a FIFO with no writer");
        fs::remove_file(place).unwrap();
        fs::write(place, kept).unwrap();
        fs::set_permissions(place, Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            check(&kind),
            Ok(()),
            "the entry back at {}",
            place.display()
        );
    }
    let moved = scratch.0.join("moved");
    fs::rename(&kind, &moved).unwrap();
    let no_directory = Err(format!("{} is no directory", kind.display()));
    assert_eq!(check(&kind), no_directory, "no kind");
    symlink(&moved, &kind).unwrap();
    assert_eq!(check(&kind), no_directory, "a link to the kind's directory");
    fs::remove_file(&kind).unwrap();
    fs::write(&kind, "no directory\n").unwrap();
    assert_eq!(check(&kind), no_directory, "a file at the kind's name");
    for named in ["/", "..", "kind/.."] {
        let refused = check(Path::new(named)).unwrap_err();
        assert!(
            refused.ends_with(" names no directory beside a receipt"),
            "{named}: {refused}"
        );
    }
}

#[test]
fn seed_links_the_receipt_s_three_lines_at_mode_0644_and_check_passes_them() {
    let scratch = Scratch::new("kind-receipt-seeds");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let (lock, listing) = (hexdigest(KEPT.0.as_bytes()), hexdigest(KEPT.1.as_bytes()));
    let receipt = Receipt::new(COMMIT, &lock, &listing).unwrap();
    assert_eq!(seed(&kind, &receipt), Ok(()));
    let seeded = seed_of(&kind);
    assert_eq!(
        fs::read_to_string(&seeded).unwrap(),
        text(COMMIT, KEPT.0, KEPT.1)
    );
    let meta = fs::symlink_metadata(&seeded).unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.permissions().mode() & 0o7777, 0o644);
    assert_eq!(meta.nlink(), 1);
    assert_eq!(
        names_in(&scratch.0),
        ["kestrike-kind", "kestrike-kind.seed"]
    );
    assert_eq!(check(&kind), Ok(()));
    fs::write(kind.join(LOCK), "other-lock\n").unwrap();
    assert_eq!(
        check(&kind),
        Err(unreceipted(&kind)),
        "the lock replaced behind the seeding"
    );
}

#[test]
fn seed_leaves_an_entry_that_stands_at_the_receipt_s_name() {
    let scratch = Scratch::new("kind-receipt-stands");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let seeded = seed_of(&kind);
    let stands = Err(format!(
        "{} stands, the receipt of an earlier seeding",
        seeded.display()
    ));
    let digest = hexdigest(b"x");
    let receipt = Receipt::new(COMMIT, &digest, &digest).unwrap();
    let victim = scratch.0.join("victim");
    fs::write(&victim, "victim\n").unwrap();
    fs::write(&seeded, "earlier\n").unwrap();
    assert_eq!(seed(&kind, &receipt), stands, "a file");
    assert_eq!(fs::read_to_string(&seeded).unwrap(), "earlier\n");
    fs::remove_file(&seeded).unwrap();
    symlink(&victim, &seeded).unwrap();
    assert_eq!(seed(&kind, &receipt), stands, "a link to a file");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "victim\n");
    assert_eq!(fs::read_link(&seeded).unwrap(), victim);
    fs::remove_file(&seeded).unwrap();
    symlink("nowhere", &seeded).unwrap();
    assert_eq!(seed(&kind, &receipt), stands, "a dangling link");
    assert!(!scratch.0.join("nowhere").exists());
    fs::remove_file(&seeded).unwrap();
    fs::create_dir(&seeded).unwrap();
    assert_eq!(seed(&kind, &receipt), stands, "a directory");
    assert_eq!(
        names_in(&scratch.0),
        ["kestrike-kind", "kestrike-kind.seed", "victim"],
        "a refused seeding leaves no further entry"
    );
}

#[test]
fn a_receipt_takes_lowercase_hexadecimal_digits_of_its_three_lengths_alone() {
    let digest = hexdigest(b"x");
    let long = format!("{COMMIT}{}", "0".repeat(24));
    assert!(Receipt::new(COMMIT, &digest, &digest).is_some());
    assert!(Receipt::new(&long, &digest, &digest).is_some());
    for commit in [
        &COMMIT[1..],
        &format!("{COMMIT}0"),
        &COMMIT.to_uppercase(),
        "",
        &long[1..],
    ] {
        assert!(Receipt::new(commit, &digest, &digest).is_none(), "{commit}");
    }
    for other in [
        &digest[1..],
        &format!("{digest}0"),
        &digest.to_uppercase(),
        COMMIT,
    ] {
        assert!(Receipt::new(COMMIT, other, &digest).is_none(), "{other}");
        assert!(Receipt::new(COMMIT, &digest, other).is_none(), "{other}");
    }
    let newline = format!("{}\n", &COMMIT[1..]);
    assert!(Receipt::new(&newline, &digest, &digest).is_none());
}

fn returned<T: Send + 'static>(
    fifo: &Path,
    call: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::os::unix::fs::OpenOptionsExt;
    let (sent, received) = std::sync::mpsc::channel();
    let ran = std::thread::spawn(move || {
        let _ = sent.send(call());
    });
    let value = received
        .recv_timeout(std::time::Duration::from_secs(5))
        .ok();
    if value.is_none() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
    }
    let _ = ran.join();
    value
}

#[test]
fn check_and_seed_refuse_a_fifo_at_the_name_of_the_directory_that_holds_the_kind_and_wait_for_no_writer()
 {
    let scratch = Scratch::new("kind-receipt-fifo");
    let beside = scratch.0.join("beside");
    let path = std::ffi::CString::new(beside.to_str().unwrap()).unwrap();
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o644) }, 0);
    let kind = beside.join("kestrike-kind");
    let refused = Err(format!("{}: NotADirectory", beside.display()));
    let named = kind.clone();
    assert_eq!(
        returned(&beside, move || check(&named)),
        Some(refused.clone()),
        "check returns within five seconds"
    );
    let seeded = returned(&beside, move || {
        let digest = hexdigest(b"x");
        seed(&kind, &Receipt::new(COMMIT, &digest, &digest).unwrap())
    });
    assert_eq!(seeded, Some(refused), "seed returns within five seconds");
}

#[test]
fn check_passes_where_the_kind_s_directory_and_the_directory_that_holds_it_grant_search_alone() {
    let scratch = Scratch::new("kind-receipt-searched");
    let beside = scratch.0.join("beside");
    let kind = beside.join("kestrike-kind");
    fs::create_dir_all(&kind).unwrap();
    fs::write(kind.join(LOCK), KEPT.0).unwrap();
    fs::write(kind.join(LISTING), KEPT.1).unwrap();
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let modes = |mode: u32| {
        for dir in [&kind, &beside] {
            fs::set_permissions(dir, Permissions::from_mode(mode)).unwrap();
        }
    };
    modes(0o111);
    let listed = fs::read_dir(&beside)
        .map(drop)
        .map_err(|error| error.kind());
    let searched = check(&kind);
    modes(0o755);
    assert_eq!(
        listed,
        Err(std::io::ErrorKind::PermissionDenied),
        "the mode denies this process a read of the directory, so the case runs as a user the mode binds"
    );
    assert_eq!(searched, Ok(()));
    fs::remove_file(seed_of(&kind)).unwrap();
    fs::set_permissions(&beside, Permissions::from_mode(0o311)).unwrap();
    let digest = hexdigest(b"x");
    let seeded = seed(&kind, &Receipt::new(COMMIT, &digest, &digest).unwrap());
    modes(0o755);
    assert_eq!(
        seeded,
        Ok(()),
        "a seeding under a parent that grants write and search alone"
    );
    assert!(seed_of(&kind).is_file());
}

#[test]
fn seed_refuses_a_kind_that_is_no_directory_and_links_no_receipt() {
    let scratch = Scratch::new("kind-receipt-unkind");
    let kind = scratch.0.join("kestrike-kind");
    let digest = hexdigest(b"x");
    let receipt = Receipt::new(COMMIT, &digest, &digest).unwrap();
    let no_directory = Err(format!("{} is no directory", kind.display()));
    assert_eq!(seed(&kind, &receipt), no_directory, "no kind");
    assert!(names_in(&scratch.0).is_empty(), "no kind");
    fs::write(&kind, "no directory\n").unwrap();
    assert_eq!(seed(&kind, &receipt), no_directory, "a file");
    fs::remove_file(&kind).unwrap();
    fs::create_dir(scratch.0.join("elsewhere")).unwrap();
    symlink("elsewhere", &kind).unwrap();
    assert_eq!(seed(&kind, &receipt), no_directory, "a link to a directory");
    assert_eq!(
        names_in(&scratch.0),
        ["elsewhere", "kestrike-kind"],
        "a refused seeding links no receipt"
    );
    fs::remove_file(&kind).unwrap();
    fs::create_dir(&kind).unwrap();
    assert_eq!(seed(&kind, &receipt), Ok(()), "a directory with no file");
    assert_eq!(
        fs::read_to_string(seed_of(&kind)).unwrap(),
        format!("seeded {COMMIT}\n{digest}  {LOCK}\n{digest}  {LISTING}\n"),
        "the receipt holds the caller's digests"
    );
}

#[test]
fn check_opens_for_reading_a_regular_file_alone_and_refuses_a_socket_at_each_of_its_three_names() {
    let scratch = Scratch::new("kind-receipt-special");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let places = [
        (seed_of(&kind), own.as_str()),
        (kind.join(LOCK), KEPT.0),
        (kind.join(LISTING), KEPT.1),
    ];
    for (ahead, (place, bytes)) in places.iter().enumerate() {
        let no_file = Err(format!("{} is no regular file", place.display()));
        receipted(&kind, own.as_bytes());
        let opened = |row: &str| {
            READ_OPENS.set(0);
            assert_eq!(check(&kind), no_file, "{row}");
            assert_eq!(
                READ_OPENS.get(),
                ahead as u32,
                "{row}: the read opens are those of the regular files ahead of it"
            );
        };
        fs::remove_file(place).unwrap();
        socket_at(place);
        opened("a socket");
        fs::remove_file(place).unwrap();
        let path = std::ffi::CString::new(place.to_str().unwrap()).unwrap();
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o644) }, 0);
        opened("a FIFO with no writer");
        fs::remove_file(place).unwrap();
        symlink("/dev/null", place).unwrap();
        opened("a link to a device");
        fs::remove_file(place).unwrap();
        fs::write(place, bytes).unwrap();
        // `check` refuses a receipt that its group or others may write. `set_permissions` gives the
        // restored entry mode 0644 under every umask and every inherited default ACL.
        fs::set_permissions(place, Permissions::from_mode(0o644)).unwrap();
        READ_OPENS.set(0);
        assert_eq!(check(&kind), Ok(()), "the entry back");
        assert_eq!(READ_OPENS.get(), 3, "one read open a regular file");
    }
}

#[test]
fn check_refuses_an_entry_s_type_ahead_of_the_receipt_s_mode_and_hashes_behind_its_refusals() {
    let scratch = Scratch::new("kind-receipt-order");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let seed = seed_of(&kind);
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let shared = format!(
        "{} has a second name, or its group or others may write it",
        seed.display()
    );
    let judged = |row: &str, refusal: String| {
        KEPT_READS.set(0);
        assert_eq!(check(&kind), Err(refusal), "{row}");
        assert_eq!(KEPT_READS.get(), 0, "{row}: no kept file is read");
    };
    receipted(&kind, own.as_bytes());
    KEPT_READS.set(0);
    assert_eq!(check(&kind), Ok(()));
    assert_eq!(KEPT_READS.get(), 2, "a passing check reads both kept files");
    fs::set_permissions(&seed, Permissions::from_mode(0o664)).unwrap();
    judged("a receipt its group may write", shared);
    fs::remove_file(kind.join(LISTING)).unwrap();
    let listing = kind.join(LISTING);
    judged(
        "no listing beside a receipt its group may write",
        format!("{} is no regular file", listing.display()),
    );
    fs::set_permissions(&seed, Permissions::from_mode(0o644)).unwrap();
    judged(
        "no listing",
        format!("{} is no regular file", listing.display()),
    );
    fs::write(&listing, KEPT.1).unwrap();
    receipted(&kind, own.replacen("seeded", "SEEDED", 1).as_bytes());
    judged("a first line of another form", unreceipted(&kind));
}

#[test]
fn check_takes_the_digest_of_a_file_longer_than_one_read_block() {
    let scratch = Scratch::new("kind-receipt-blocks");
    let block = 1 << 20;
    let lock = "l".repeat(block + 1);
    let listing = "c".repeat(2 * block);
    let kind = kind_of(&scratch, &lock, &listing);
    receipted(&kind, text(COMMIT, &lock, &listing).as_bytes());
    assert_eq!(check(&kind), Ok(()));
    for (name, kept, at) in [(LOCK, &lock, block), (LISTING, &listing, 2 * block - 1)] {
        let mut changed = kept.clone().into_bytes();
        changed[at] = b'x';
        fs::write(kind.join(name), &changed).unwrap();
        assert_eq!(
            check(&kind),
            Err(unreceipted(&kind)),
            "{name}: one byte changed at offset {at}"
        );
        fs::write(kind.join(name), kept).unwrap();
        assert_eq!(check(&kind), Ok(()), "{name} back");
    }
}

#[test]
fn a_kind_whose_name_ends_at_a_line_end_is_held_to_its_own_receipt_beside_a_sibling_s() {
    let scratch = Scratch::new("kind-receipt-line-end");
    let sibling = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&sibling, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let ended = scratch.0.join("kestrike-kind\n");
    fs::create_dir(&ended).unwrap();
    fs::write(ended.join(LOCK), KEPT.0).unwrap();
    fs::write(ended.join(LISTING), KEPT.1).unwrap();
    assert_eq!(
        check(&ended),
        Err(format!("{} is no regular file", seed_of(&ended).display())),
        "the sibling's receipt is not this kind's"
    );
    receipted(&ended, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    assert_eq!(check(&ended), Ok(()));
    assert_eq!(check(&sibling), Ok(()));
}

#[test]
fn check_judges_the_bytes_of_the_file_it_opened_where_another_file_takes_the_entry_s_name() {
    let scratch = Scratch::new("kind-receipt-descriptor");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let other = text(COMMIT, "other-lock\n", "c v2\n");
    let aside = scratch.0.join("aside");
    let rows = [
        (seed_of(&kind), other.as_str()),
        (kind.join(LOCK), "other-lock\n"),
        (kind.join(LISTING), "c v2\n"),
    ];
    for (path, replaced) in rows {
        receipted(&kind, own.as_bytes());
        assert_eq!(check(&kind), Ok(()), "{}: as seeded", path.display());
        let ran = Rc::new(Cell::new(0));
        let (seen, entry, moved) = (Rc::clone(&ran), path.clone(), aside.clone());
        let bytes = replaced.to_owned();
        OPENED.set(Some(Box::new(move |opened: &OsStr| {
            if Some(opened) == entry.file_name() {
                fs::rename(&entry, &moved).unwrap();
                fs::write(&entry, &bytes).unwrap();
                fs::set_permissions(&entry, Permissions::from_mode(0o644)).unwrap();
                seen.set(seen.get() + 1);
            }
        })));
        let judged = check(&kind);
        OPENED.set(None);
        assert_eq!(ran.get(), 1, "{}: the exchange ran", path.display());
        assert_eq!(
            judged,
            Ok(()),
            "{}: the check reads the file it opened",
            path.display()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), replaced);
        assert_eq!(
            check(&kind),
            Err(unreceipted(&kind)),
            "{}: a later check reads the file that took the name",
            path.display()
        );
        fs::rename(&aside, &path).unwrap();
    }
}

const SELECTED: [(Kept, &str, &str, &str); 2] = [
    (Kept::Lock, LOCK, KEPT.0, "other-lock\n"),
    (Kept::Listing, LISTING, KEPT.1, "c v2\n"),
];

#[test]
fn judged_returns_the_selected_file_s_bytes_and_refuses_both_files_where_either_holds_another_digest()
 {
    let scratch = Scratch::new("kind-receipt-judged");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    for (selected, name, kept, _) in SELECTED {
        assert_eq!(judged(&kind, selected), Ok(kept.into()), "{name}");
    }
    for (_, name, kept, other) in SELECTED {
        fs::write(kind.join(name), other).unwrap();
        for (selected, asked, _, _) in SELECTED {
            assert_eq!(
                judged(&kind, selected),
                Err(unreceipted(&kind)),
                "{asked} asked with {name} replaced"
            );
        }
        fs::write(kind.join(name), kept).unwrap();
    }
}

type Changed = (Box<dyn FnMut(&OsStr)>, Rc<Cell<u32>>);

fn changing(entry: PathBuf, aside: PathBuf, other: &'static str, in_place: bool) -> Changed {
    let ran = Rc::new(Cell::new(0));
    let seen = Rc::clone(&ran);
    let hook = move |name: &OsStr| {
        if Some(name) == entry.file_name() {
            if !in_place {
                fs::rename(&entry, &aside).unwrap();
            }
            fs::write(&entry, other).unwrap();
            seen.set(seen.get() + 1);
        }
    };
    (Box::new(hook), ran)
}

#[test]
fn judged_returns_the_bytes_the_receipt_comparison_read_where_the_file_changes_behind_it() {
    let scratch = Scratch::new("kind-receipt-judged-behind");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let aside = scratch.0.join("aside");
    for (selected, name, kept, other) in SELECTED {
        for in_place in [false, true] {
            let row = format!("{name}, written in place: {in_place}");
            let path = kind.join(name);
            let (hook, ran) = changing(path.clone(), aside.clone(), other, in_place);
            JUDGED.set(Some(hook));
            let read = judged(&kind, selected);
            JUDGED.set(None);
            assert_eq!(ran.get(), 1, "{row}: the change ran");
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                other,
                "{row}: the name holds the other bytes when the read returns"
            );
            assert_eq!(read, Ok(kept.into()), "{row}");
            assert_eq!(
                judged(&kind, selected),
                Err(unreceipted(&kind)),
                "{row}: a later read takes the changed file"
            );
            if in_place {
                fs::write(&path, kept).unwrap();
            } else {
                fs::rename(&aside, &path).unwrap();
            }
        }
    }
}

#[test]
fn judged_reads_the_file_it_opened_where_the_name_or_the_bytes_change_behind_the_open() {
    let scratch = Scratch::new("kind-receipt-judged-opened");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let aside = scratch.0.join("aside");
    for (selected, name, kept, other) in SELECTED {
        for in_place in [false, true] {
            let row = format!("{name}, written in place: {in_place}");
            let path = kind.join(name);
            let (hook, ran) = changing(path.clone(), aside.clone(), other, in_place);
            OPENED.set(Some(hook));
            let read = judged(&kind, selected);
            OPENED.set(None);
            assert_eq!(ran.get(), 1, "{row}: the change ran");
            if in_place {
                assert_eq!(
                    read,
                    Err(unreceipted(&kind)),
                    "{row}: the read takes the bytes written into the opened file"
                );
                fs::write(&path, kept).unwrap();
            } else {
                assert_eq!(
                    read,
                    Ok(kept.into()),
                    "{row}: the read takes the opened file and not the one at its name"
                );
                fs::rename(&aside, &path).unwrap();
            }
        }
    }
}

#[test]
fn bytes_of_refuses_a_longer_file_with_its_read_one_byte_past_the_limit() {
    let scratch = Scratch::new("kind-receipt-bounded");
    let path = scratch.0.join(LOCK);
    fs::write(&path, "k".repeat(KEPT_LIMIT + 2)).unwrap();
    let file = File::open(&path).unwrap();
    let read = bytes_of(&file, &path);
    let at = (&mut &file).stream_position().unwrap();
    let refusal = format!("{} holds more than {KEPT_LIMIT} bytes", path.display());
    assert_eq!(
        (read, at),
        (Err(refusal), KEPT_LIMIT as u64 + 1),
        "the read stops at the first byte past the limit and leaves the next unread"
    );
}

#[test]
fn a_kept_file_of_the_limit_s_length_is_read_whole_and_one_byte_longer_is_refused() {
    let scratch = Scratch::new("kind-receipt-limit");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    let most = "k".repeat(KEPT_LIMIT);
    let longer = "k".repeat(KEPT_LIMIT + 1);
    for (selected, name, kept, _) in SELECTED {
        let both = |long: &str| match selected {
            Kept::Lock => text(COMMIT, long, KEPT.1),
            Kept::Listing => text(COMMIT, KEPT.0, long),
        };
        fs::write(kind.join(name), &most).unwrap();
        receipted(&kind, both(&most).as_bytes());
        assert_eq!(check(&kind), Ok(()), "{name} of {KEPT_LIMIT} bytes");
        let read = judged(&kind, selected).expect("a file of the limit's length");
        assert!(read == most.as_bytes(), "{name}: every byte is returned");
        fs::write(kind.join(name), &longer).unwrap();
        receipted(&kind, both(&longer).as_bytes());
        let refusal = format!(
            "{} holds more than {KEPT_LIMIT} bytes",
            kind.join(name).display()
        );
        assert_eq!(
            check(&kind),
            Err(refusal.clone()),
            "{name}, one byte longer"
        );
        for (asked, _, _, _) in SELECTED {
            assert_eq!(judged(&kind, asked), Err(refusal.clone()), "{name}");
        }
        fs::write(kind.join(name), kept).unwrap();
    }
}

#[test]
fn check_names_the_descriptors_directory_where_it_does_not_resolve_at_a_read_open() {
    let scratch = Scratch::new("kind-receipt-descriptors");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let seed = seed_of(&kind);
    assert_eq!(check_through(Path::new("/proc/self/fd"), &kind), Ok(()));
    let absent = scratch.0.join("absent");
    assert_eq!(
        check_through(&absent, &kind),
        Err(format!(
            "{}: {} does not resolve, which the read needs",
            seed.display(),
            absent.display()
        )),
        "a directory that does not resolve"
    );
    let planted = scratch.0.join("planted");
    fs::create_dir(&planted).unwrap();
    for number in 0..1024 {
        fs::write(
            planted.join(number.to_string()),
            text(COMMIT, KEPT.0, KEPT.1),
        )
        .unwrap();
    }
    assert_eq!(
        check_through(&planted, &kind),
        Err(format!(
            "{}: {} is no directory of a procfs, which the read needs",
            seed.display(),
            planted.display()
        )),
        "a directory off procfs that holds a file under each descriptor's number"
    );
    assert_eq!(check(&kind), Ok(()));
}

#[test]
fn check_names_a_kept_file_whose_read_open_is_denied() {
    if rustix::process::geteuid().is_root() {
        println!("skipped: root opens a file of mode 0");
        return;
    }
    let scratch = Scratch::new("kind-receipt-denied");
    let kind = kind_of(&scratch, KEPT.0, KEPT.1);
    receipted(&kind, text(COMMIT, KEPT.0, KEPT.1).as_bytes());
    let seed = seed_of(&kind);
    fs::set_permissions(&seed, Permissions::from_mode(0o000)).unwrap();
    assert_eq!(
        check(&kind),
        Err(format!("{}: PermissionDenied", seed.display()))
    );
    fs::set_permissions(&seed, Permissions::from_mode(0o644)).unwrap();
    assert_eq!(check(&kind), Ok(()));
}

#[derive(Debug, PartialEq, Eq)]
struct Staged {
    names: Vec<String>,
    mode: u32,
    links: u64,
    text: String,
}

#[derive(Default)]
struct Steps {
    dir: PathBuf,
    unnamed: Option<i32>,
    descriptors_gone: bool,
    link: Option<(bool, i32)>,
    look: Option<i32>,
    at_link: RefCell<Vec<Staged>>,
}

impl Files for Steps {
    fn open_unnamed(&self, directory: &Path) -> io::Result<File> {
        match self.unnamed {
            Some(errno) => Err(io::Error::from_raw_os_error(errno)),
            None => Disk.open_unnamed(directory),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        !self.descriptors_gone && Disk.exists(path)
    }

    fn link(&self, file: &File, directory: &File, name: &OsStr) -> io::Result<()> {
        let meta = file.metadata()?;
        let text = fs::read_to_string(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let seen = Staged {
            names: names_in(&self.dir),
            mode: meta.mode() & 0o7777,
            links: meta.nlink(),
            text,
        };
        self.at_link.borrow_mut().push(seen);
        match self.link {
            None => Disk.link(file, directory, name),
            Some((made, errno)) => {
                if made {
                    Disk.link(file, directory, name)?;
                }
                Err(io::Error::from_raw_os_error(errno))
            }
        }
    }

    fn standing(&self, directory: &File, created: FileId, name: &OsStr) -> io::Result<Standing> {
        match self.look {
            Some(errno) => Err(io::Error::from_raw_os_error(errno)),
            None => Disk.standing(directory, created, name),
        }
    }
}

fn kind_in(scratch: &Scratch, row: &str) -> (PathBuf, PathBuf) {
    let dir = scratch.0.join(row);
    fs::create_dir(&dir).unwrap();
    let kind = dir.join("kestrike-kind");
    fs::create_dir(&kind).unwrap();
    fs::write(kind.join(LOCK), KEPT.0).unwrap();
    fs::write(kind.join(LISTING), KEPT.1).unwrap();
    (dir, kind)
}

fn kept_receipt() -> Receipt {
    let (lock, listing) = (hexdigest(KEPT.0.as_bytes()), hexdigest(KEPT.1.as_bytes()));
    Receipt::new(COMMIT, &lock, &listing).unwrap()
}

#[test]
fn seed_links_the_receipt_s_name_behind_its_mode_and_its_three_lines() {
    let scratch = Scratch::new("kind-receipt-link-boundary");
    let (dir, kind) = kind_in(&scratch, "seeded");
    let steps = Steps {
        dir: dir.clone(),
        ..Steps::default()
    };
    assert_eq!(seed_with(&steps, &kind, &kept_receipt()), Ok(()));
    let staged = Staged {
        names: vec!["kestrike-kind".to_owned()],
        mode: 0o644,
        links: 0,
        text: text(COMMIT, KEPT.0, KEPT.1),
    };
    assert_eq!(
        *steps.at_link.borrow(),
        [staged],
        "at the link the directory holds the kind alone, and the file with no name holds the receipt"
    );
    assert_eq!(names_in(&dir), ["kestrike-kind", "kestrike-kind.seed"]);
    assert_eq!(check(&kind), Ok(()));
}

#[test]
fn seed_reads_the_receipt_s_name_behind_a_link_that_returns_an_error() {
    let scratch = Scratch::new("kind-receipt-link-outcome");
    let own = text(COMMIT, KEPT.0, KEPT.1);
    let rows = [
        ("made-then-full", true, libc::ENOSPC, None, Ok(())),
        ("made-then-exists", true, libc::EEXIST, None, Ok(())),
        ("unmade-full", false, libc::ENOSPC, None, Err("StorageFull")),
        (
            "unmade-exists",
            false,
            libc::EEXIST,
            None,
            Err("AlreadyExists"),
        ),
        (
            "made-unread",
            true,
            libc::ENOSPC,
            Some(libc::EIO),
            Err("StorageFull, and the receipt may stand: "),
        ),
    ];
    for (row, made, errno, look, wanted) in rows {
        let (dir, kind) = kind_in(&scratch, row);
        let steps = Steps {
            dir: dir.clone(),
            link: Some((made, errno)),
            look,
            ..Steps::default()
        };
        let judged = seed_with(&steps, &kind, &kept_receipt());
        let seeded = seed_of(&kind);
        match (wanted, look) {
            (Ok(()), _) => assert_eq!(judged, Ok(()), "{row}"),
            (Err(kind), None) => {
                assert_eq!(
                    judged,
                    Err(format!("{}: {kind}", seeded.display())),
                    "{row}"
                );
            }
            (Err(lead), Some(_)) => {
                let line = judged.unwrap_err();
                let lead = format!("{}: {lead}", seeded.display());
                assert!(
                    line.starts_with(&lead) && line.len() > lead.len(),
                    "{row}: {line}"
                );
            }
        }
        match made {
            true => {
                assert_eq!(fs::read_to_string(&seeded).unwrap(), own, "{row}");
                assert_eq!(fs::metadata(&seeded).unwrap().nlink(), 1, "{row}");
            }
            false => assert_eq!(names_in(&dir), ["kestrike-kind"], "{row}"),
        }
    }
}

#[test]
fn seed_names_the_capability_it_needs_where_the_open_of_a_file_with_no_name_fails() {
    let scratch = Scratch::new("kind-receipt-capability");
    let unnamed = "its directory takes no file without a name (O_TMPFILE), which a seeding needs";
    let rows = [
        ("unsupported", libc::EOPNOTSUPP, false, unnamed),
        ("a-directory", libc::EISDIR, false, unnamed),
        (
            "no-descriptors",
            libc::ENOENT,
            true,
            "/proc/self/fd does not resolve, which a seeding needs",
        ),
        ("no-entry", libc::ENOENT, false, "NotFound"),
        ("denied", libc::EACCES, false, "PermissionDenied"),
    ];
    for (row, errno, descriptors_gone, said) in rows {
        let (dir, kind) = kind_in(&scratch, row);
        let steps = Steps {
            dir: dir.clone(),
            unnamed: Some(errno),
            descriptors_gone,
            ..Steps::default()
        };
        assert_eq!(
            seed_with(&steps, &kind, &kept_receipt()),
            Err(format!("{}: {said}", seed_of(&kind).display())),
            "{row}"
        );
        assert!(steps.at_link.borrow().is_empty(), "{row}: no link is tried");
        assert_eq!(names_in(&dir), ["kestrike-kind"], "{row}");
    }
}

#[test]
fn seed_and_check_refuse_a_kind_whose_name_holds_a_nul_as_a_path_and_an_error_s_kind() {
    let scratch = Scratch::new("kind-receipt-nul");
    let kind = scratch.0.join(OsStr::from_bytes(b"kestrike\0kind"));
    assert_eq!(
        seed(&kind, &kept_receipt()),
        Err(format!("{}: InvalidInput", kind.display()))
    );
    assert_eq!(
        check(&kind),
        Err(format!("{}: InvalidInput", seed_of(&kind).display()))
    );
    assert!(names_in(&scratch.0).is_empty());
}
