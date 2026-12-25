use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::bound::{Begun, Concluding, concluded};
use super::super::inputs::{Given, InForce};
use super::super::output::{AHEAD as AT_ATTEMPT, Attempt, WRITERS};
use super::super::receipt::Receipt;
use super::super::receipt::tests::Gated;
use super::super::run_lines::concluded_line;
use super::super::store::Locked;
use super::super::store::tests::{Held, remove, state};
use super::super::{ReceiptError, SoakFailure};
use super::{PARTIAL_SUFFIX, Step, replaceable};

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

fn conclude(receipt: &mut Receipt) -> io::Result<()> {
    receipt.conclude(&concluded_line(&Ok(None)), Duration::from_secs(20))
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
    conclude(&mut receipt).unwrap();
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
    conclude(&mut receipt).unwrap();
    let concluded = both(&path);
    ended(receipt);
    drop(lock);
    remove(&state);
    assert_eq!(at_open, (Some(String::new()), None));
    assert_eq!(running, (Some(String::new()), Some(lines(&[RUN]))));
    assert_eq!(concluded, (Some(lines(&[RUN, &passed()])), None));
}

const EXISTS: &str = "exists, and the run writes its lines to a new file of that name: move the entry to another \
                      name, which keeps what it holds, and run again";

#[test]
fn an_entry_at_the_partial_s_name_refuses_the_open_and_the_entry_and_the_receipt_keep_their_bytes()
{
    const LEFT: &str = "the lines of a run that was killed, longer than a next run's first line\n";
    let state = state("partial-left");
    let lock = Held::acquire(&state).unwrap();
    let rows = [("standing", true), ("absent", false)].map(|(name, stands)| {
        let path = state.join(name);
        if stands {
            fs::write(&path, EARLIER).unwrap();
        }
        fs::write(partial(&path), LEFT).unwrap();
        fs::set_permissions(partial(&path), fs::Permissions::from_mode(0o640)).unwrap();
        let refused = Locked::under(&lock)
            .open_receipt(&path, &inputs())
            .map(drop);
        let mode = fs::metadata(partial(&path)).unwrap().mode() & 0o777;
        (path.clone(), stands, refused, both(&path), mode)
    });
    drop(lock);
    remove(&state);
    for (path, stands, refused, left, mode) in rows {
        assert_eq!(
            refused,
            Err(format!("receipt: {}.partial {EXISTS}", path.display())),
            "stands={stands}: the open"
        );
        assert_eq!(
            (left, mode),
            (
                (stands.then(|| EARLIER.to_owned()), Some(LEFT.to_owned())),
                0o640
            ),
            "stands={stands}: ((the receipt's bytes, the entry's bytes), the entry's mode)"
        );
    }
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
    conclude(&mut first).unwrap();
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
        conclude(&mut receipt).unwrap();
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

fn hung_up(reader: &fs::File) -> bool {
    use std::os::fd::AsRawFd;
    let mut polled = libc::pollfd {
        fd: reader.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that names `reader`'s open descriptor, and `poll` reads and
    // writes that one entry.
    assert!(unsafe { libc::poll(&raw mut polled, 1, 0) } >= 0);
    polled.revents & libc::POLLHUP != 0
}

#[test]
fn an_entry_made_at_the_partial_s_name_behind_the_open_fails_the_first_line_and_keeps_what_it_holds()
 {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    const OTHER: &str = "another file's bytes\n";
    let state = state("partial-taken");
    let path = state.join("receipt");
    let taken = partial(&path);
    let elsewhere = state.join("elsewhere");
    let lock = Held::acquire(&state).unwrap();
    let end = |how: &mut fs::OpenOptions| how.custom_flags(libc::O_NONBLOCK).open(&taken);
    type Made = fn(&Path, &Path);
    let rows: [(&str, Made); 5] = [
        ("a whole receipt of one name", |taken, _| {
            fs::write(taken, OTHER).unwrap();
        }),
        ("a symbolic link", |taken, elsewhere| {
            std::os::unix::fs::symlink(elsewhere, taken).unwrap();
        }),
        ("a regular file with a second name", |taken, elsewhere| {
            fs::hard_link(elsewhere, taken).unwrap();
        }),
        ("a directory", |taken, _| fs::create_dir(taken).unwrap()),
        ("a FIFO with a reader", |taken, _| {
            crate::bind::fixture::make_fifo(taken);
        }),
    ];
    let mut seen = Vec::new();
    for (what, make) in rows {
        fs::write(&path, EARLIER).unwrap();
        fs::write(&elsewhere, OTHER).unwrap();
        let mut receipt = opened(&path, &lock);
        make(&taken, &elsewhere);
        let made = fs::symlink_metadata(&taken).unwrap();
        let reader = (made.file_type().is_fifo()).then(|| end(fs::OpenOptions::new().read(true)));
        let reader = reader.map(Result::unwrap);
        let first = put(&mut receipt, RUN).map_err(|error| error.raw_os_error());
        let next = put(&mut receipt, CUT).is_err();
        ended(receipt);
        let opened = reader.as_ref().map(hung_up);
        let control = reader.as_ref().map(|reader| {
            drop(end(fs::OpenOptions::new().write(true)).unwrap());
            hung_up(reader)
        });
        let left = fs::symlink_metadata(&taken).unwrap();
        let stands = (left.ino(), left.mode(), left.len()) == (made.ino(), made.mode(), made.len());
        let held = made.is_file().then(|| read(&taken));
        seen.push((
            what,
            first,
            next,
            stands,
            held,
            read(&path),
            read(&elsewhere),
        ));
        match made.is_dir() {
            true => fs::remove_dir(&taken).unwrap(),
            false => fs::remove_file(&taken).unwrap(),
        }
        assert_eq!(
            (opened, control),
            (
                reader.as_ref().map(|_| false),
                reader.as_ref().map(|_| true)
            ),
            "{what}: (a writer opened the FIFO in the run, the control: one that opens it hangs it up)"
        );
    }
    drop(lock);
    remove(&state);
    for (what, first, next, stands, held, receipt, elsewhere) in seen {
        assert_eq!(first, Err(Some(libc::EEXIST)), "{what}: the first line");
        assert_eq!(
            (next, stands, receipt.as_deref(), elsewhere.as_deref()),
            (true, true, Some(EARLIER), Some(OTHER)),
            "{what}: (a later line is refused, the entry stands, the receipt's bytes, the other file's bytes)"
        );
        if let Some(held) = held {
            assert_eq!(held.as_deref(), Some(OTHER), "{what}: the entry's bytes");
        }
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
    let replaced = conclude(&mut receipt).map_err(|error| error.raw_os_error());
    ended(receipt);
    let behind_replaced = both(&path);
    fs::remove_file(partial(&path)).unwrap();
    fs::write(&path, EARLIER).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    fs::remove_file(partial(&path)).unwrap();
    let removed = conclude(&mut receipt).map_err(|error| error.raw_os_error());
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
    conclude(&mut receipt).unwrap();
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

fn names(directory: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn a_receipt_directory_that_another_replaces_behind_the_open_fails_the_first_line_and_gains_no_entry()
 {
    let state = state("partial-directory-moved");
    let (held, aside) = (state.join("receipts"), state.join("receipts-aside"));
    fs::create_dir(&held).unwrap();
    let path = held.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    fs::rename(&held, &aside).unwrap();
    fs::create_dir(&held).unwrap();
    let first = put(&mut receipt, RUN).map_err(|error| error.raw_os_error());
    ended(receipt);
    let left = (names(&aside), names(&held), read(&aside.join("receipt")));
    drop(lock);
    fs::remove_dir_all(&aside).unwrap();
    fs::remove_dir(&held).unwrap();
    remove(&state);
    assert_eq!(first, Err(Some(libc::ESTALE)), "the first line");
    assert_eq!(
        left,
        (vec!["receipt".into()], Vec::new(), Some(EARLIER.to_owned())),
        "(the entries of the directory the run opened, the entries of the one at its path, the receipt)"
    );
}

#[test]
fn a_run_gives_its_owner_to_a_new_file_as_root_or_as_the_receipt_s_owner_alone() {
    let rows = [
        ((1000, 0), true),
        ((1000, 1000), true),
        ((0, 0), true),
        ((1000, 1001), false),
        ((0, 1000), false),
    ];
    for ((owner, user), expected) in rows {
        assert_eq!(
            replaceable(owner, user),
            expected,
            "a receipt of user {owner} and a run of user {user}"
        );
    }
}

#[test]
fn a_line_with_the_concluded_line_s_text_that_an_ordinary_write_takes_publishes_nothing() {
    let state = state("partial-written-conclusion");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    put(&mut receipt, &passed()).unwrap();
    let behind = both(&path);
    ended(receipt);
    drop(lock);
    remove(&state);
    assert_eq!(
        behind,
        (Some(EARLIER.to_owned()), Some(lines(&[RUN, &passed()])))
    );
}

#[test]
fn a_concluded_receipt_refuses_a_later_line_and_keeps_its_bytes() {
    let state = state("partial-sealed");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    conclude(&mut receipt).unwrap();
    let late = put(&mut receipt, "a late line\n").map_err(|error| error.to_string());
    let again = conclude(&mut receipt).map_err(|error| error.to_string());
    ended(receipt);
    let left = both(&path);
    drop(lock);
    remove(&state);
    let sealed = Err("the receipt is concluded".to_owned());
    assert_eq!((late, again), (sealed.clone(), sealed));
    assert_eq!(left, (Some(lines(&[RUN, &passed()])), None));
}

#[test]
fn a_run_that_gave_a_line_up_concludes_into_its_partial_file_and_leaves_the_earlier_receipt() {
    let state = state("partial-given-up");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let gate = Gated::at(Attempt::Part);
    let mut receipt = opened(&path, &lock);
    gate.release.send(()).unwrap();
    put(&mut receipt, RUN).unwrap();
    receipt.write_all(CUT.as_bytes()).unwrap();
    let reached = [0, 1].map(|_| gate.reached.recv_timeout(Duration::from_secs(20)).is_ok());
    let pending = receipt.flush().map_err(|error| error.kind());
    for _ in 0..2 {
        gate.release.send(()).unwrap();
    }
    let concluded = conclude(&mut receipt).is_err();
    ended(receipt);
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert_eq!(
        (reached, pending),
        ([true, true], Err(io::ErrorKind::WouldBlock)),
        "premise: the cut line's write waited at the gate, and its result was never collected"
    );
    assert!(concluded, "the conclusion of a receipt that lacks a result");
    assert_eq!(
        left,
        (
            Some(EARLIER.to_owned()),
            Some(lines(&[RUN, CUT, &passed()]))
        )
    );
}

#[test]
fn a_conclusion_whose_wait_ends_ahead_of_the_rename_leaves_the_earlier_receipt_at_its_name() {
    let state = state("partial-late-rename");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    let gate = Gated::at(Attempt::Publish(Step::Sync));
    let mut receipt = opened(&path, &lock);
    put(&mut receipt, RUN).unwrap();
    let line = concluded_line(&Ok(None));
    let waited =
        (receipt.conclude(&line, Duration::from_millis(100))).map_err(|error| error.kind());
    let reached = gate.reached.recv_timeout(Duration::from_secs(20)).is_ok();
    let held = both(&path);
    drop(gate.release);
    ended(receipt);
    let left = both(&path);
    drop(lock);
    remove(&state);
    assert!(
        reached,
        "premise: the output thread waited ahead of the partial file's sync"
    );
    assert_eq!(waited, Err(io::ErrorKind::TimedOut));
    let stays = (Some(EARLIER.to_owned()), Some(lines(&[RUN, &passed()])));
    assert_eq!(
        (held, left),
        (stays.clone(), stays),
        "(while the output thread waits, once it has ended)"
    );
}

#[test]
fn a_directory_sync_that_fails_behind_the_rename_fails_the_run_with_its_receipt_at_the_receipt_s_name()
 {
    let state = state("partial-unsynced-directory");
    let path = state.join("receipt");
    fs::write(&path, EARLIER).unwrap();
    let lock = Held::acquire(&state).unwrap();
    AT_ATTEMPT.set(Some(Box::new(|attempt| match attempt {
        Attempt::Publish(Step::Settle) => Err(io::Error::from_raw_os_error(libc::EIO)),
        _ => Ok(()),
    })));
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
    let error = ReceiptError::of(&io::Error::from_raw_os_error(libc::EIO));
    assert_eq!(
        outcome,
        Ok(Some(SoakFailure::Receipt {
            error,
            withdrawn: None,
        }))
    );
    assert_eq!(left, (Some(lines(&[RUN, &passed()])), None));
}
