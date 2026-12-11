use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::receipt::{LISTING, LOCK, Receipt, check, seed};
use crate::paths::tests::Scratch;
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

fn listed(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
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
    assert_eq!(std::os::unix::fs::MetadataExt::nlink(&meta), 1);
    assert_eq!(listed(&scratch.0), ["kestrike-kind", "kestrike-kind.seed"]);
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
        listed(&scratch.0),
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
    let searched = check(&kind);
    modes(0o755);
    assert_eq!(searched, Ok(()));
}
