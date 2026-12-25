use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::bound::{Begun, concluded};
use super::super::inputs::{Given, InForce};
use super::super::output::{AHEAD as AT_ATTEMPT, Attempt, WRITERS};
use super::super::receipt::Receipt;
use super::super::run_lines::concluded_line;
use super::super::store::Locked;
use super::super::store::tests::{Held, remove, state};
use super::super::{ReceiptError, SoakFailure};
use super::PARTIAL_SUFFIX;

const EARLIER: &str = "an earlier receipt, whole\n";
const RUN: &str = "the run line\n";
const CUT: &str = "a cut line\n";

fn inputs() -> InForce {
    InForce::acceptance(Given {
        value: false,
        given: false,
    })
}

fn partial(receipt: &Path) -> PathBuf {
    let mut name = receipt.as_os_str().to_owned();
    name.push(PARTIAL_SUFFIX);
    PathBuf::from(name)
}

fn opened(receipt: &Path, lock: &Held) -> Receipt {
    Locked::under(lock)
        .open_receipt(receipt, &inputs())
        .unwrap()
}

fn put(receipt: &mut Receipt, line: &str) -> io::Result<()> {
    receipt.write_all(line.as_bytes())?;
    loop {
        match receipt.flush() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => std::thread::yield_now(),
            flushed => return flushed,
        }
    }
}

fn passed() -> String {
    format!("{}\n", concluded_line(&Ok(None)))
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn both(receipt: &Path) -> (Option<String>, Option<String>) {
    (read(receipt), read(&partial(receipt)))
}

fn ended(receipt: Receipt) {
    drop(receipt);
    super::super::acceptance_tests::until("the output thread never ended", || {
        WRITERS.unfinished() == 0
    });
}

fn lines(written: &[&str]) -> String {
    inputs().receipt_line() + &written.concat()
}

#[test]
fn an_earlier_receipt_stands_whole_until_the_concluded_line_and_the_run_s_lines_replace_it_there() {
    let state = state("partial-standing");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    let at_open = both(&path);
    put(&mut receipt, RUN).unwrap();
    put(&mut receipt, CUT).unwrap();
    let running = both(&path);
    put(&mut receipt, &passed()).unwrap();
    let concluded = both(&path);
    ended(receipt);
    drop(lock);
    remove(&state);
    assert_eq!(at_open, (Some(EARLIER.to_owned()), None), "behind the open");
    assert_eq!(
        running,
        (Some(EARLIER.to_owned()), Some(lines(&[RUN, CUT]))),
        "behind the run line and a cut line"
    );
    assert_eq!(
        concluded,
        (Some(lines(&[RUN, CUT, &passed()])), None),
        "behind the concluded line"
    );
}

/// The output thread's `count`th write of a record's part fails with `ENOSPC`. The hook goes to the receipt
/// that the calling thread opens next.
fn full_at(count: usize) {
    let mut parts = 0;
    AT_ATTEMPT.set(Some(Box::new(move |attempt| {
        parts += usize::from(attempt == Attempt::Part);
        match attempt == Attempt::Part && parts == count {
            true => Err(io::Error::from_raw_os_error(libc::ENOSPC)),
            false => Ok(()),
        }
    })));
}

fn unwritten() -> Option<SoakFailure> {
    let error = ReceiptError::of(&io::Error::from_raw_os_error(libc::ENOSPC));
    Some(SoakFailure::Receipt {
        error,
        withdrawn: None,
    })
}

#[test]
fn a_write_error_behind_the_first_line_leaves_the_earlier_receipt_whole_and_the_run_s_lines_in_the_partial_file()
 {
    let state = state("partial-second-line");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    full_at(2);
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    let refused = put(&mut receipt, CUT).map_err(|error| error.raw_os_error());
    let outcome = concluded(
        Begun {
            receipt,
            begun: true,
        },
        Ok(None),
        Duration::from_secs(20),
    );
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(refused, Err(Some(libc::ENOSPC)), "the second line");
    assert!(
        matches!(outcome, Ok(Some(SoakFailure::Receipt { .. }))),
        "a run with no failure whose receipt ended at a failed line: {outcome:?}"
    );
    assert_eq!(left, (Some(EARLIER.to_owned()), Some(lines(&[RUN]))));
}

#[test]
fn a_write_error_at_the_concluded_line_leaves_the_earlier_receipt_whole_and_fails_the_run_as_a_receipt_failure()
 {
    let state = state("partial-concluded-line");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    full_at(3);
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    put(&mut receipt, CUT).unwrap();
    let outcome = concluded(
        Begun {
            receipt,
            begun: true,
        },
        Ok(None),
        Duration::from_secs(20),
    );
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(outcome, Ok(unwritten()));
    assert_eq!(left, (Some(EARLIER.to_owned()), Some(lines(&[RUN, CUT]))));
}

#[test]
fn a_run_that_concludes_through_the_run_s_own_last_line_publishes_its_receipt_and_passes() {
    let state = state("partial-concluded");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    let outcome = concluded(
        Begun {
            receipt,
            begun: true,
        },
        Ok(None),
        Duration::from_secs(20),
    );
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(outcome, Ok(None));
    assert_eq!(left, (Some(lines(&[RUN, &passed()])), None));
}

#[test]
fn a_run_that_ends_ahead_of_its_concluded_line_leaves_its_lines_in_the_partial_file() {
    let state = state("partial-unconcluded");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    put(&mut receipt, CUT).unwrap();
    ended(receipt);
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(
        left,
        (Some(EARLIER.to_owned()), Some(lines(&[RUN, CUT]))),
        "a run that is killed or parks writes no concluded line"
    );
}

#[test]
fn a_new_receipt_stays_empty_at_its_name_until_its_concluded_line() {
    let state = state("partial-new");
    let path = state.join("receipt");
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    let at_open = both(&path);
    put(&mut receipt, RUN).unwrap();
    let running = both(&path);
    put(&mut receipt, &passed()).unwrap();
    let concluded = both(&path);
    ended(receipt);
    drop(lock);
    remove(&state);
    assert_eq!(at_open, (Some(String::new()), None));
    assert_eq!(running, (Some(String::new()), Some(lines(&[RUN]))));
    assert_eq!(concluded, (Some(lines(&[RUN, &passed()])), None));
}

#[test]
fn a_partial_file_an_earlier_run_left_keeps_its_bytes_until_the_next_run_s_first_line_empties_it() {
    const LEFT: &str = "the lines of a run that was killed\n";
    let state = state("partial-left");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    fs::write(partial(&path), LEFT).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    let at_open = both(&path);
    put(&mut receipt, RUN).unwrap();
    let running = both(&path);
    ended(receipt);
    drop(lock);
    remove(&state);
    assert_eq!(at_open, (Some(EARLIER.to_owned()), Some(LEFT.to_owned())));
    assert_eq!(running, (Some(EARLIER.to_owned()), Some(lines(&[RUN]))));
}

#[test]
fn a_second_run_at_the_receipt_s_path_is_refused_ahead_of_the_first_run_s_rename_and_behind_it() {
    let states = ["partial-first-run", "partial-second-run"].map(state);
    let path = states[0].with_extension("receipt");
    fs::write(&path, EARLIER).unwrap();
    let locks = [0, 1].map(|at| Held::acquire(&states[at]).unwrap());
    let second = || {
        Locked::under(&locks[1])
            .open_receipt(&path, &inputs())
            .map(drop)
    };
    let mut first = opened(&path, &locks[0]);
    put(&mut first, RUN).unwrap();
    let running = second();
    put(&mut first, &passed()).unwrap();
    let published = (read(&path), second());
    ended(first);
    let behind = second();
    drop(locks);
    fs::remove_file(&path).unwrap();
    for state in &states {
        remove(state);
    }
    let held = Err(format!(
        "receipt: {}: another run holds this receipt",
        path.display()
    ));
    assert_eq!(running, held, "while the first run writes");
    assert_eq!(
        published,
        (Some(lines(&[RUN, &passed()])), held),
        "behind the rename, the name holds the file the first run wrote and still holds locked"
    );
    assert_eq!(behind, Ok(()), "once the first run's receipt has closed");
}

#[test]
fn a_receipt_reached_through_a_symbolic_link_or_a_descriptor_s_path_takes_its_lines_in_place() {
    use std::os::fd::AsRawFd;
    let state = state("partial-links");
    let target = state.join("target");
    let link = state.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    fs::write(&target, EARLIER).unwrap();
    let held = fs::File::open(&target).unwrap();
    let through = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let lock = Held::acquire(&state).unwrap();
    let seen = [&link, &through].map(|named| {
        fs::write(&target, EARLIER).unwrap();
        let mut receipt = opened(named, &lock);
        let at_open = read(&target);
        put(&mut receipt, RUN).unwrap();
        put(&mut receipt, &passed()).unwrap();
        ended(receipt);
        let mut entries: Vec<_> = fs::read_dir(&state)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        (at_open, read(&target), entries)
    });
    drop((held, lock));
    remove(&state);
    for (at_open, written, entries) in seen {
        assert_eq!(at_open, Some(EARLIER.to_owned()), "behind the open");
        assert_eq!(
            written,
            Some(lines(&[RUN, &passed()])),
            "the first line empties the file the name leads to, and each line goes to it"
        );
        assert_eq!(
            entries,
            ["bind.lock", "link", "target"],
            "the run makes no partial file"
        );
    }
}

#[test]
fn an_entry_at_the_partial_s_name_that_is_no_regular_file_of_one_name_fails_the_first_line_and_stays()
 {
    let state = state("partial-taken");
    let path = state.join("receipt");
    let taken = partial(&path);
    let elsewhere = state.join("elsewhere");
    let lock = Held::acquire(&state).unwrap();
    type Made = fn(&Path, &Path);
    let rows: [(&str, Made, i32); 3] = [
        (
            "a symbolic link",
            |taken, elsewhere| std::os::unix::fs::symlink(elsewhere, taken).unwrap(),
            libc::ELOOP,
        ),
        (
            "a regular file with a second name",
            |taken, elsewhere| fs::hard_link(elsewhere, taken).unwrap(),
            libc::EEXIST,
        ),
        (
            "a directory",
            |taken, _| fs::create_dir(taken).unwrap(),
            libc::EISDIR,
        ),
    ];
    let mut seen = Vec::new();
    for (what, make, errno) in rows {
        fs::write(&path, EARLIER).unwrap();
        fs::write(&elsewhere, "another file's bytes\n").unwrap();
        make(&taken, &elsewhere);
        let mut receipt = opened(&path, &lock);
        let first = put(&mut receipt, RUN).map_err(|error| error.raw_os_error());
        let next = put(&mut receipt, CUT).is_err();
        ended(receipt);
        let stands = fs::symlink_metadata(&taken).is_ok();
        seen.push((what, first, next, stands, read(&path), read(&elsewhere)));
        match fs::symlink_metadata(&taken).unwrap().is_dir() {
            true => fs::remove_dir(&taken).unwrap(),
            false => fs::remove_file(&taken).unwrap(),
        }
        assert_eq!(
            seen.last().unwrap().1,
            Err(Some(errno)),
            "{what}: the first line's error"
        );
    }
    drop(lock);
    remove(&state);
    for (what, _, next, stands, receipt, elsewhere) in seen {
        assert_eq!(
            (next, stands, receipt.as_deref(), elsewhere.as_deref()),
            (true, true, Some(EARLIER), Some("another file's bytes\n")),
            "{what}: (a later line is refused, the entry stands, the receipt's bytes, the other file's bytes)"
        );
    }
}

#[test]
fn a_receipt_s_name_or_partial_name_that_leads_elsewhere_at_the_concluded_line_is_left_as_it_stands()
 {
    const OTHER: &str = "a file another writer put at the receipt's name\n";
    let state = state("partial-moved");
    let path = state.join("receipt");
    let other = state.join("other");
    let lock = Held::acquire(&state).unwrap();
    fs::write(&path, EARLIER).unwrap();
    fs::write(&other, OTHER).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    fs::rename(&other, &path).unwrap();
    let replaced = put(&mut receipt, &passed()).map_err(|error| error.raw_os_error());
    ended(receipt);
    let behind_replaced = both(&path);
    fs::remove_file(partial(&path)).unwrap();
    fs::write(&path, EARLIER).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    fs::remove_file(partial(&path)).unwrap();
    let removed = put(&mut receipt, &passed()).map_err(|error| error.raw_os_error());
    ended(receipt);
    let behind_removed = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(
        (replaced, behind_replaced),
        (
            Err(Some(libc::ESTALE)),
            (Some(OTHER.to_owned()), Some(lines(&[RUN, &passed()])))
        ),
        "another file at the receipt's name keeps its bytes, and the run's lines stay in the partial file"
    );
    assert_eq!(
        (removed, behind_removed),
        (Err(Some(libc::ENOENT)), (Some(EARLIER.to_owned()), None)),
        "a partial file whose name was removed publishes nothing"
    );
}

#[test]
fn a_regular_receipt_whose_partial_name_passes_255_bytes_is_refused_with_no_entry_made_or_changed()
{
    let state = state("partial-long-name");
    let lock = Held::acquire(&state).unwrap();
    let open = |name: &str| {
        let path = state.join(name);
        let opened = Locked::under(&lock).open_receipt(&path, &inputs());
        (path, opened.map(drop))
    };
    let long = "r".repeat(248);
    let (absent, new) = open(&long);
    let made = absent.exists();
    fs::write(&absent, EARLIER).unwrap();
    let (_, standing) = open(&long);
    let kept = read(&absent);
    let (fits, short) = open(&"r".repeat(247));
    let entries = fs::read_dir(&state).unwrap().count();
    drop(lock);
    remove(&state);
    let refusal = Err(format!(
        "receipt: {}: the run writes its lines to this name with .partial behind it, which would hold 256 \
         bytes, and a file name holds at most 255",
        absent.display()
    ));
    assert_eq!((new, made), (refusal.clone(), false), "a new receipt");
    assert_eq!(
        (standing, kept.as_deref()),
        (refusal, Some(EARLIER)),
        "a receipt that stood"
    );
    assert_eq!(
        (short, fits.file_name().map(|name| name.len()), entries),
        (Ok(()), Some(247), 3),
        "(a name of 247 bytes opens, its length, the entries: the lock file and the two receipts)"
    );
}

#[test]
fn a_published_receipt_has_the_mode_of_the_receipt_that_stood_and_leaves_that_file_under_its_other_name()
 {
    let state = state("partial-mode");
    let path = state.join("receipt");
    let other_name = state.join("kept");
    fs::write(&path, EARLIER).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    fs::hard_link(&path, &other_name).unwrap();
    let earlier = fs::metadata(&path).unwrap().ino();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    let partial_mode = fs::metadata(partial(&path)).unwrap().mode() & 0o777;
    put(&mut receipt, &passed()).unwrap();
    ended(receipt);
    let published = fs::metadata(&path).unwrap();
    let left = (read(&path), read(&other_name));
    drop(lock);
    remove(&state);
    assert_eq!(
        (partial_mode, published.mode() & 0o777),
        (0o640, 0o640),
        "(the partial file's mode, the published receipt's mode)"
    );
    assert_ne!(
        published.ino(),
        earlier,
        "the published receipt is another file"
    );
    assert_eq!(
        left,
        (Some(lines(&[RUN, &passed()])), Some(EARLIER.to_owned())),
        "(the receipt's name, the earlier receipt's other name)"
    );
}
