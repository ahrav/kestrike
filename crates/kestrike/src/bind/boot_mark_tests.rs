//! The mark of the boot refuses a start by the boot it holds, is laid over no entry, and is removed only as the
//! file a removal names.
//!
//! - REFUSED-BY-BOOT: an admission refuses every mark but the well-formed id of another boot beside the
//!   well-formed id of the running one, and leaves a mark it refuses as it stood. It judges each entry at a
//!   process's aside name the same way, ahead of the mark's name, and leaves a stale one where it stands. It
//!   judges an entry only as the held directory's own entry on that directory's mount: an entry on another
//!   mount, one whose mount ID the kernel does not give and one whose mount does not read refuse the start
//!   at the read, whatever the file there holds.
//! - CREATE-ONLY: a lay takes a name that links nothing and leaves every entry that stands at it. Behind its
//!   directory's sync it answers that its mark stands only where the directory's own entry at the name, on
//!   the directory's mount, is the file it laid.
//! - REMOVES-ITS-FILE: a lift and an admission's removal take the mark's name only while it links their file,
//!   put back an entry of another writer that reached the name behind their look, and leave that entry at the
//!   process's name where the mark's name is taken again ahead of the return. Each of their two looks holds
//!   the entry it reads to the directory's mount: an entry that a look finds under a file mounted at the
//!   mark's name or at the process's name is never unlinked, and is renamed only back to the mark's name
//!   from the process's, for a thread in
//!   the mount namespace of the directory's descriptor and for one in another. Where the look at the
//!   process's name finds their file with no link left, they unlink nothing there.
//!
//! The ids are written out here and the expected standings are worked by hand from the kernel's form of a boot
//! id: five groups of 8, 4, 4, 4 and 12 lowercase hexadecimal digits, joined by hyphens.

use std::cell::RefCell;
use std::ffi::{CString, OsStr};
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::authority_tests::states;
use super::configfs_pin_tests::{
    MOUNT_FAILED, NO_MOUNT, in_a_copy_by, mount_code, own_user_namespace,
};
use super::fixture::{ReplayScratch, not_run, run_body};
use super::record_step::{Reached, RecordStep, Scripted, scripted_run};
use super::{BootMarkRefusal, HeldDirectory, MarkedBoot, OwnerLock};

const MARK: &str = "cell-unstopped";
const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const EARLIER: &str = "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f";

/// A state directory of one case with its owner lock taken, removed at the drop.
struct State {
    dir: PathBuf,
    lock: OwnerLock,
}

impl State {
    fn new() -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let dir = crate::scratch::own_dir(&states(owner), "boot-mark", 0o700);
        let lock = OwnerLock::acquire(&dir).unwrap();
        Self { dir, lock }
    }

    fn mark(&self) -> PathBuf {
        self.dir.join(MARK)
    }

    /// Each entry of the directory but the owner lock's file: its name, its inode and, for a regular file, its
    /// bytes.
    fn entries(&self) -> Vec<(String, u64, Option<Vec<u8>>)> {
        entries_of(&self.dir)
    }
}

/// Each entry of the directory at `dir` but the owner lock's file: its name, its inode and, for a regular file,
/// its bytes.
fn entries_of(dir: &Path) -> Vec<(String, u64, Option<Vec<u8>>)> {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_name() != "bind.lock")
        .map(|entry| {
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            let bytes = meta.is_file().then(|| fs::read(entry.path()).unwrap());
            (entry.file_name().into_string().unwrap(), meta.ino(), bytes)
        })
        .collect();
    entries.sort();
    entries
}

impl Drop for State {
    /// A panicking case keeps its own panic: the removal's error is checked only outside an unwind.
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.dir);
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

/// An answer as a case compares it: `ok`, a refusal's variant, or a failed step's name with its error's kind.
fn told<T>(answer: Result<T, BootMarkRefusal>) -> String {
    match answer {
        Ok(_) => "ok".to_owned(),
        Err(BootMarkRefusal::Step(step, error)) => format!("{step}: {:?}", error.kind()),
        Err(refusal) => format!("{refusal:?}"),
    }
}

fn steps(reached: &Reached) -> Vec<RecordStep> {
    reached.iter().map(|(step, _)| *step).collect()
}

fn inode(path: &Path) -> u64 {
    fs::symlink_metadata(path).unwrap().ino()
}

/// The name a removal by this process renames the mark's entry to.
fn aside(state: &State) -> PathBuf {
    state
        .dir
        .join(format!("{MARK}.{}.aside", std::process::id()))
}

/// The names that two processes' removals rename the mark's entry to: this process's, and one with the
/// largest id a `u32` spells, which the name's form admits and no process of the host holds.
fn asides() -> [String; 2] {
    [std::process::id(), u32::MAX].map(|pid| format!("{MARK}.{pid}.aside"))
}

/// An answer as its caller reads it: `ok`, or the refusal's own text.
fn said<T>(answer: Result<T, BootMarkRefusal>) -> String {
    answer.map_or_else(|refusal| refusal.to_string(), |_| "ok".to_owned())
}

/// The words of the refusal of an entry that holds the running boot's id, which stand behind the entry's
/// name.
const CURRENT: &str = "holds this boot's id: a process may have taken this state directory's device in this \
                       boot, and no stop of it was proven; reboot the host before the next start";

/// The steps of a removal that unlinks its file, and of one that puts another writer's entry back.
const REMOVAL: [RecordStep; 6] = [
    RecordStep::Probe,
    RecordStep::Rename,
    RecordStep::Probe,
    RecordStep::Unlink,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
const RETURN: [RecordStep; 6] = [
    RecordStep::Probe,
    RecordStep::Rename,
    RecordStep::Probe,
    RecordStep::Rename,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];
/// The steps of a lay whose mark stands: the file ahead of its link, the directory behind it, and the look at
/// the name behind the directory's sync.
const LAY: [RecordStep; 7] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
    RecordStep::Probe,
];

/// A hook that runs `act` at the `nth` occurrence of `at` in a run, counted from 1, and at no other step.
fn at_step(
    at: RecordStep,
    nth: usize,
    mut act: impl FnMut() + 'static,
) -> impl FnMut(RecordStep) + 'static {
    let mut seen = 0;
    move |step| {
        seen += usize::from(step == at);
        if step == at && seen == nth {
            act();
        }
    }
}

/// Another writer's mark of the running boot: a file that holds [`BOOT`], made at a side name of the state
/// directory and held open, so that its inode names that one file until the case ends.
struct Another {
    side: PathBuf,
    inode: u64,
    _held: fs::File,
}

impl Another {
    fn new(state: &State) -> Self {
        let side = state.dir.join("another");
        fs::write(&side, BOOT).unwrap();
        let held = fs::File::open(&side).unwrap();
        let inode = held.metadata().unwrap().ino();
        Self {
            side,
            inode,
            _held: held,
        }
    }

    /// A hook that renames the file onto `to` at the `nth` occurrence of `at`, over whatever stands there, as
    /// a writer that takes no part in a removal's steps does.
    fn arriving(
        &self,
        at: RecordStep,
        nth: usize,
        to: PathBuf,
    ) -> impl FnMut(RecordStep) + 'static {
        let side = self.side.clone();
        at_step(at, nth, move || fs::rename(&side, &to).unwrap())
    }

    /// The entries of a state directory that holds this file at the mark's name and nothing else.
    fn alone(&self) -> [(String, u64, Option<Vec<u8>>); 1] {
        [(MARK.to_owned(), self.inode, Some(BOOT.as_bytes().to_vec()))]
    }
}

type Run<'a> = Box<dyn FnOnce() -> Result<(), BootMarkRefusal> + 'a>;

/// A removal over `state` with the inode and the bytes of the file it is to remove: a lift of a mark laid
/// there, or an admission over a stale mark.
fn removal(state: &State, lift: bool) -> (u64, &'static str, Run<'_>) {
    if lift {
        let laid = state.lock.lay_boot_mark(BOOT).unwrap();
        let run = Box::new(move || state.lock.lift_boot_mark(laid));
        (inode(&state.mark()), BOOT, run)
    } else {
        fs::write(state.mark(), EARLIER).unwrap();
        let run = Box::new(|| state.lock.admit_boot(Some(BOOT)));
        (inode(&state.mark()), EARLIER, run)
    }
}

/// REFUSED-BY-BOOT: a mark is current where it holds the running boot's id byte for byte, stale only where it
/// and the running boot's id are two well-formed ids, malformed where its own bytes are no id, and unbooted
/// where it holds an id and the running boot's does not read as one. A judgment that takes every mark of
/// other bytes for stale, or that tells a mark stale against a running boot's id of no form, fails it.
#[test]
fn a_mark_is_stale_only_as_one_well_formed_id_beside_another() {
    let judged = [
        (BOOT, BOOT, MarkedBoot::Current),
        (EARLIER, BOOT, MarkedBoot::Stale),
        // An id's bytes with a line end, in upper case, with a hyphen moved, one digit short, and no bytes.
        (
            "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d\n",
            BOOT,
            MarkedBoot::Malformed,
        ),
        (
            "F0E1D2C3-B4A5-4968-8776-5A4B3C2D1E0F",
            BOOT,
            MarkedBoot::Malformed,
        ),
        (
            "f0e1d2c3b-4a5-4968-8776-5a4b3c2d1e0f",
            BOOT,
            MarkedBoot::Malformed,
        ),
        (
            "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0",
            BOOT,
            MarkedBoot::Malformed,
        ),
        ("", BOOT, MarkedBoot::Malformed),
        // A running boot's id of no form: a mark that repeats it is this boot's, another id proves no boot
        // ended, and other bytes are no id.
        ("b1", "b1", MarkedBoot::Current),
        (EARLIER, "b1", MarkedBoot::Unbooted),
        (EARLIER, "", MarkedBoot::Unbooted),
        ("b2", "b1", MarkedBoot::Malformed),
    ];
    for (held, boot, standing) in judged {
        assert_eq!(
            MarkedBoot::of(held.as_bytes(), boot),
            standing,
            "{held:?} in {boot:?}"
        );
    }
    assert_eq!(
        MarkedBoot::of(&[0xff; 36], BOOT),
        MarkedBoot::Malformed,
        "no text"
    );
}

/// REFUSED-BY-BOOT: an admission refuses a mark of the running boot, a mark of no boot's id, a mark of
/// another boot beside a running boot's id of no form, and every mark where the boot's id was not read, and
/// an entry at the mark's name that is a directory or a link, a link to nothing among them. Each refused entry
/// stands as it stood, by its
/// inode and its bytes. With no mark every start is admitted and nothing is written. An admission that takes
/// an unread boot for one that admits, or that removes a mark it cannot tell stale, fails it, and so does one
/// that takes a link to nothing for no mark.
#[test]
fn an_admission_refuses_every_mark_it_cannot_tell_stale_and_leaves_it_standing() {
    let state = State::new();
    for boot in [Some(BOOT), Some("b1"), None] {
        assert_eq!(
            told(state.lock.admit_boot(boot)),
            "ok",
            "no mark in {boot:?}"
        );
    }
    assert_eq!(
        state.entries(),
        [],
        "an admission over no mark writes nothing"
    );

    let refused = [
        (BOOT, Some(BOOT), "Current"),
        ("b1", Some("b1"), "Current"),
        ("no boot's id", Some(BOOT), "Malformed"),
        // Another boot's id with a line end behind it: an entry longer than an id is none.
        (
            "f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f\n",
            Some(BOOT),
            "Malformed",
        ),
        (
            "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d\n",
            Some(BOOT),
            "Malformed",
        ),
        (EARLIER, Some("b1"), "Unbooted"),
        (EARLIER, None, "Unread"),
        (BOOT, None, "Unread"),
        ("no boot's id", None, "Unread"),
    ];
    for (held, boot, refusal) in refused {
        fs::write(state.mark(), held).unwrap();
        let before = state.entries();
        let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(boot));
        assert_eq!(told(answer), refusal, "{held:?} in {boot:?}");
        assert_eq!(
            steps(&reached),
            [],
            "{held:?} in {boot:?}: no removal is begun"
        );
        assert_eq!(state.entries(), before, "{held:?} in {boot:?}");
        fs::remove_file(state.mark()).unwrap();
    }

    // A directory and a link to another boot's mark: neither is read as a mark, and neither is followed. A
    // link to nothing is an entry at the name as well, whatever the boot's id: it is no absent mark.
    fs::create_dir(state.mark()).unwrap();
    let before = state.entries();
    let answer = told(state.lock.admit_boot(Some(BOOT)));
    assert!(answer.starts_with("read: "), "a directory: {answer}");
    assert_eq!(state.entries(), before, "a directory");
    fs::remove_dir(state.mark()).unwrap();
    fs::write(state.dir.join("elsewhere"), EARLIER).unwrap();
    symlink("elsewhere", state.mark()).unwrap();
    let before = state.entries();
    let answer = told(state.lock.admit_boot(Some(BOOT)));
    assert!(answer.starts_with("read: "), "a link: {answer}");
    assert_eq!(state.entries(), before, "a link");
    fs::remove_file(state.mark()).unwrap();
    symlink("nowhere", state.mark()).unwrap();
    let before = state.entries();
    for boot in [Some(BOOT), Some("b1"), None] {
        let answer = told(state.lock.admit_boot(boot));
        assert!(
            answer.starts_with("read: "),
            "a link to nothing in {boot:?}: {answer}"
        );
        assert_eq!(state.entries(), before, "a link to nothing in {boot:?}");
    }
}

/// REFUSED-BY-BOOT at a process's aside name. A removal renames the mark's entry to a name of its process
/// ahead of its comparison, so a return that failed, or a process that ended between the two renames, leaves
/// the entry there, while the mark's name links nothing or links the entry that made the return fail. An
/// admission judges such an entry as it judges the
/// mark, at this process's name and at another process's alike: the running boot's id, bytes of no id, another
/// boot's id beside a running boot's id of no form, and any bytes where the boot's id was not read each refuse
/// the start in the mark's own words, with the entry's name in the place of the mark's, and so do a directory,
/// a link to a stale file and a link to nothing at the name. The refusal stands ahead of both answers that
/// admit: where the mark's name links nothing, and beside another boot's mark at that name, which stays with
/// no removal begun. Each entry stands as it stood, by its inode and its bytes. An admission that reads the
/// mark's name alone fails it, and so do one that lists only where the mark's name links nothing, one that
/// reads its own process's name alone or other processes' names alone, one that takes an entry for stale
/// beside a boot's id it did not read, and one that follows a link at the name.
#[test]
fn an_entry_at_a_process_s_aside_name_is_judged_as_the_mark_is_ahead_of_both_admitting_answers() {
    type Stand = fn(&Path);
    let state = State::new();
    let reboot = "reboot the host before the next start";
    let current = CURRENT.to_owned();
    let malformed = format!("holds no boot's id; {reboot} and remove the file");
    let unbooted = format!("stands and the host's boot id is malformed; {reboot}");
    let unread = format!("stands and the host's boot id cannot be read; {reboot}");
    let refused = [
        (BOOT, Some(BOOT), &current),
        ("b1", Some("b1"), &current),
        ("no boot's id", Some(BOOT), &malformed),
        (EARLIER, Some("b1"), &unbooted),
        (EARLIER, None, &unread),
        (BOOT, None, &unread),
    ];
    // A directory and two links at the name: none is read as a mark and none is followed.
    let stood: [(&str, Stand, Stand); 3] = [
        (
            "a directory",
            |entry| fs::create_dir(entry).unwrap(),
            |entry| fs::remove_dir(entry).unwrap(),
        ),
        (
            "a link to a stale file",
            |entry| symlink("elsewhere", entry).unwrap(),
            |entry| fs::remove_file(entry).unwrap(),
        ),
        (
            "a link to nothing",
            |entry| symlink("nowhere", entry).unwrap(),
            |entry| fs::remove_file(entry).unwrap(),
        ),
    ];
    for aside in asides() {
        let entry = state.dir.join(&aside);
        for (held, boot, why) in refused {
            // With the mark's name linking nothing, and beside another boot's mark there.
            for marked in [false, true] {
                fs::write(&entry, held).unwrap();
                if marked {
                    fs::write(state.mark(), EARLIER).unwrap();
                }
                let before = state.entries();
                let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(boot));
                let row = format!("{held:?} at {aside} in {boot:?}, another boot's mark: {marked}");
                assert_eq!(said(answer), format!("{aside} {why}"), "{row}");
                assert_eq!(steps(&reached), [], "{row}: no removal is begun");
                assert_eq!(state.entries(), before, "{row}");
                fs::remove_file(&entry).unwrap();
                if marked {
                    fs::remove_file(state.mark()).unwrap();
                }
            }
        }
        fs::write(state.dir.join("elsewhere"), EARLIER).unwrap();
        for (what, stand, clear) in stood {
            stand(&entry);
            let before = state.entries();
            let answer = said(state.lock.admit_boot(Some(BOOT)));
            let read = format!("{aside}: read: ");
            assert!(answer.starts_with(&read), "{what} at {aside}: {answer}");
            assert_eq!(state.entries(), before, "{what} at {aside}");
            clear(&entry);
        }
        fs::remove_file(state.dir.join("elsewhere")).unwrap();
    }
}

/// REFUSED-BY-BOOT for a stale entry at a process's aside name: the well-formed id of another boot beside the
/// well-formed id of the running one gives no refusal of its own, at this process's name and at another
/// process's. The admission writes nothing there: each entry stands by its inode and its bytes, with no step
/// reached. A stale mark at the mark's name is removed through this process's name, so its removal needs that
/// name free. While the stale entry stands there the admission refuses at the removal's rename aside, and
/// every entry stands. With that name free it removes the mark by a removal's own steps, and the other
/// process's entry stands as it stood. An admission that refuses every entry at an aside name fails it, and
/// so does one that unlinks a stale entry there, to make room at its own name or for any other reason.
#[test]
fn a_stale_entry_at_an_aside_name_admits_the_start_and_stands() {
    let state = State::new();
    let [own, other] = asides();
    for aside in [&own, &other] {
        fs::write(state.dir.join(aside), EARLIER).unwrap();
    }
    let before = state.entries();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
    assert_eq!(said(answer), "ok");
    assert_eq!(steps(&reached), [], "no step is reached");
    assert_eq!(state.entries(), before);

    fs::write(state.mark(), EARLIER).unwrap();
    let before = state.entries();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
    assert_eq!(
        told(answer),
        "rename aside: AlreadyExists",
        "a stale mark beside a stale entry at this process's name"
    );
    assert_eq!(steps(&reached), REMOVAL[..2], "the look and the rename");
    assert_eq!(state.entries(), before);
    fs::remove_file(state.mark()).unwrap();

    fs::remove_file(state.dir.join(&own)).unwrap();
    let before = state.entries();
    fs::write(state.mark(), EARLIER).unwrap();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
    assert_eq!(said(answer), "ok", "beside a stale mark");
    assert_eq!(steps(&reached), REMOVAL, "the stale mark's removal");
    assert_eq!(
        state.entries(),
        before,
        "the stale mark is gone and the other process's entry stands"
    );
}

/// REFUSED-BY-BOOT over two entries at aside names: a stale entry beside one of the running boot refuses the
/// start in the name of the entry that holds the running boot's id, whichever of the two the admission opens
/// first. Both entries stand through the two runs, by their inodes, and only their bytes change places. The
/// case takes the order of the two from the admission's own opens and from no listing of its own: it counts
/// the opens of each run, which grow with each entry judged. One run makes more opens than the other, so
/// that run judged the stale entry ahead of the running boot's, and the other judged the running boot's
/// entry first; the two counts stand in the failure's message. The two runs rest on one unchanged directory
/// listing its two names in one order twice, and the comparison fails where it does not. Each run reaches no
/// step and leaves both entries as they stood. An admission that judges the first listed entry alone, or
/// that admits at the first stale one, fails the run that makes more opens.
#[test]
fn a_current_entry_beside_a_stale_one_refuses_the_start_whichever_the_directory_lists_first() {
    use super::held_directory::CALLS;
    let state = State::new();
    let names = asides();
    let paths = names.each_ref().map(|name| state.dir.join(name));
    for path in &paths {
        fs::write(path, EARLIER).unwrap();
    }
    let stood = paths.each_ref().map(|path| inode(path));
    let mut opens = Vec::new();
    for (running, stale) in [(0, 1), (1, 0)] {
        fs::write(&paths[running], BOOT).unwrap();
        fs::write(&paths[stale], EARLIER).unwrap();
        let before = state.entries();
        let ahead = CALLS.get();
        let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
        opens.push(CALLS.get() - ahead);
        let row = format!("the running boot's id at {}", names[running]);
        assert_eq!(
            said(answer),
            format!("{} {CURRENT}", names[running]),
            "{row}"
        );
        assert_eq!(steps(&reached), [], "{row}: no step is reached");
        assert_eq!(state.entries(), before, "{row}");
        let stand = paths.each_ref().map(|path| inode(path));
        assert_eq!(stand, stood, "{row}: the two entries stand");
    }
    opens.sort_unstable();
    assert!(
        opens[0] < opens[1],
        "one run judges the running boot's entry alone, and the other judges the stale entry ahead of it: \
         the opens of the two runs are {opens:?}"
    );
}

/// REFUSED-BY-BOOT across the admission's two reads: the listing stands ahead of the look at the mark's name,
/// and that look stands behind the open of every listed name, so an entry of the running boot that reaches
/// the mark's name behind the listing is read there.
///
/// The first run holds the look's place. Three stale entries stand at aside names, and a file of the running
/// boot's id stands at a name that is no aside name. Behind the admission's third pin, which is the pin of
/// the last aside name it opens whatever the listing's order, another process renames that file onto the
/// mark's name, which linked nothing until then. The admission reads it there and refuses as `Current`, with
/// no step reached and the three stale entries standing. A look at the mark's name that finds no entry pins
/// nothing, so an admission that looks at the mark's name ahead of any aside name's open has made its look
/// by then: it admits and fails the run, whether it judges the entries behind that look or keeps the look's
/// answer for its end.
///
/// Three further runs hold an entry that a removal returns from a listed aside name. Two stale entries and
/// one of the running boot stand at aside names, and behind the admission's second pin another process's
/// return renames the running boot's entry onto the mark's name. Each run lists its directory once, puts the
/// running boot's id, in place, into the entry the listing gave at one position, and holds that position's
/// outcome. No entry is created, renamed or removed between that listing and the admission, so a run whose
/// admission opens the names in another order than the listing gave fails. Where the running boot's entry
/// is the first opened, the admission refuses in its aside name ahead of its second pin, and the return does
/// not run. Where it is the second, the return runs behind its pin, and the admission refuses in its aside
/// name from the file it holds. Where it is the third, it links nothing at its aside name when the admission
/// comes to it, and the look at the mark's name reads it and refuses as `Current`. In each no step is
/// reached, the stale entries stand as they stood, and the running boot's file stands by its inode: at the
/// mark's name where the return ran, at its aside name where it did not.
///
/// It shows nothing of an entry that a removal sets aside behind the listing.
#[test]
fn an_entry_returned_to_the_mark_s_name_behind_the_listing_is_read_there() {
    use super::held_directory::PINNED;
    /// Arms `act` to run behind the `nth` successful pin the calling thread makes from here on, counted
    /// from 1.
    fn behind_pin(nth: usize, act: impl FnOnce() + 'static) {
        match nth {
            0 | 1 => PINNED.set(Some(Box::new(act))),
            _ => PINNED.set(Some(Box::new(move || behind_pin(nth - 1, act)))),
        }
    }
    let stale = || Some(EARLIER.as_bytes().to_vec());
    let running = || Some(BOOT.as_bytes().to_vec());
    let [own, other] = asides();
    let names = [own, other, format!("{MARK}.{}.aside", u32::MAX - 1)];

    let state = State::new();
    for name in &names {
        fs::write(state.dir.join(name), EARLIER).unwrap();
    }
    let arriving = state.dir.join("arriving");
    fs::write(&arriving, BOOT).unwrap();
    let mut stands: Vec<_> = (names.iter())
        .map(|name| (name.clone(), inode(&state.dir.join(name)), stale()))
        .collect();
    stands.push((MARK.to_owned(), inode(&arriving), running()));
    stands.sort();
    let mark = state.mark();
    behind_pin(3, move || fs::rename(&arriving, &mark).unwrap());
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
    let unrun = PINNED.take().is_some();
    assert!(
        !unrun,
        "the file reached the mark's name behind the third pin"
    );
    assert_eq!(
        told(answer),
        "Current",
        "a file that reaches the mark's name"
    );
    assert_eq!(steps(&reached), [], "a file that reaches the mark's name");
    assert_eq!(
        state.entries(),
        stands,
        "a file that reaches the mark's name"
    );

    for position in 0..names.len() {
        let state = State::new();
        for name in &names {
            fs::write(state.dir.join(name), EARLIER).unwrap();
        }
        let listed = (state.lock.directory())
            .names_where(|name| name != b"bind.lock")
            .unwrap();
        let listed: Vec<_> = (listed.into_iter())
            .map(|name| name.into_string().unwrap())
            .collect();
        assert_eq!(
            listed.len(),
            names.len(),
            "the directory lists its three entries: {listed:?}"
        );
        let returned = state.dir.join(&listed[position]);
        fs::write(&returned, BOOT).unwrap();
        let (refusal, returns) = match position {
            0 => (format!("Aside({:?}, Current)", listed[position]), false),
            1 => (format!("Aside({:?}, Current)", listed[position]), true),
            _ => ("Current".to_owned(), true),
        };
        let mut stands: Vec<_> = (listed.iter().enumerate())
            .map(|(at, name)| match (at == position, returns) {
                (true, true) => (MARK.to_owned(), inode(&returned), running()),
                (true, false) => (name.clone(), inode(&returned), running()),
                (false, _) => (name.clone(), inode(&state.dir.join(name)), stale()),
            })
            .collect();
        stands.sort();
        let mark = state.mark();
        behind_pin(2, move || fs::rename(&returned, &mark).unwrap());
        let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
        let ran = PINNED.take().is_none();
        let row = format!("the running boot's entry listed at position {position}");
        assert_eq!((told(answer), ran), (refusal, returns), "{row}");
        assert_eq!(steps(&reached), [], "{row}");
        assert_eq!(state.entries(), stands, "{row}");
    }
}

/// REFUSED-BY-BOOT reads a process's aside name by its whole form and no other name: the mark's name, a
/// period, a process's id as a process writes it and `.aside`. The running boot's id under the mark's name
/// with the record writer's staging suffix behind it, under a name with no id, with the id 0, which no
/// process has, with an id of a leading zero, of a sign or past a `u32`, under an aside
/// name with a suffix behind it and under another record's aside name refuses no start, whether the boot's id
/// was read or not, and each entry stands. An admission that takes every name that opens with the mark's name
/// for a mark fails it, and so does one that reads the id by a parse that takes a sign or a leading zero, or
/// that takes the id 0. Beside those entries the same bytes under the name with the id 1, the least id a
/// process has, refuse the start in that name, and every entry stands: the form's bound stands between 0
/// and 1. An admission that takes an id from 2 on fails it.
#[test]
fn a_name_that_is_no_process_s_aside_name_refuses_no_start() {
    let state = State::new();
    let names = [
        "cell-unstopped.tmp",
        "cell-unstopped.aside",
        "cell-unstopped..aside",
        "cell-unstopped.0.aside",
        "cell-unstopped.04242.aside",
        "cell-unstopped.+4242.aside",
        "cell-unstopped.4294967296.aside",
        "cell-unstopped.4242.aside.tmp",
        "cell-identity.4242.aside",
    ];
    for name in names {
        fs::write(state.dir.join(name), BOOT).unwrap();
    }
    let before = state.entries();
    for boot in [Some(BOOT), None] {
        assert_eq!(said(state.lock.admit_boot(boot)), "ok", "in {boot:?}");
    }
    assert_eq!(state.entries(), before);

    let least = "cell-unstopped.1.aside";
    fs::write(state.dir.join(least), BOOT).unwrap();
    let before = state.entries();
    assert_eq!(
        said(state.lock.admit_boot(Some(BOOT))),
        format!("{least} {CURRENT}"),
        "the id 1 beside the id 0"
    );
    assert_eq!(state.entries(), before);
}

/// REFUSED-BY-BOOT reads a process's aside name in any ASCII case: a directory that folds ASCII case resolves
/// each such spelling to the entry a removal's name reaches, and a directory can hold an entry under another
/// case than a removal wrote. Under the name in upper case the running boot's id refuses the start in the entry's
/// own spelling, and so do bytes of no id under the name in mixed case, each with the entry as it stood;
/// another boot's id under the upper-case name admits the start and stays. A name that differs from the form
/// by more than ASCII case is none: in upper case the id 0, the record writer's staging name, another
/// record's aside name and the aside name with a period behind it refuse no start, and neither do two
/// spellings with a character outside ASCII, a long s in the mark's name and a joiner inside the suffix.
/// Those two rows hold the matcher's bound and show nothing of how a directory that folds names resolves
/// such a spelling. A matcher that compares the listed spelling byte for byte admits beside the first two
/// entries and fails it, and so do one that drops a trailing period ahead of its match, one that folds
/// beyond ASCII and one that passes over bytes outside ASCII.
#[test]
fn an_aside_name_stored_in_another_ascii_case_is_judged_as_the_mark_is() {
    let state = State::new();
    let malformed = "holds no boot's id; reboot the host before the next start and remove the file";
    let rows = [
        (
            "CELL-UNSTOPPED.4242.ASIDE",
            BOOT,
            format!("CELL-UNSTOPPED.4242.ASIDE {CURRENT}"),
        ),
        (
            "Cell-Unstopped.4242.aSiDe",
            "no boot's id",
            format!("Cell-Unstopped.4242.aSiDe {malformed}"),
        ),
        ("CELL-UNSTOPPED.4242.ASIDE", EARLIER, "ok".to_owned()),
        ("CELL-UNSTOPPED.0.ASIDE", BOOT, "ok".to_owned()),
        ("CELL-UNSTOPPED.TMP", BOOT, "ok".to_owned()),
        ("CELL-IDENTITY.4242.ASIDE", BOOT, "ok".to_owned()),
        ("CELL-UNSTOPPED.4242.ASIDE.", BOOT, "ok".to_owned()),
        ("cell-un\u{17f}topped.4242.aside", BOOT, "ok".to_owned()),
        ("cell-unstopped.4242.asi\u{200d}de", BOOT, "ok".to_owned()),
    ];
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for (name, held, answer) in rows {
        let entry = state.dir.join(name);
        fs::write(&entry, held).unwrap();
        let before = state.entries();
        let (told, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
        seen.push(format!(
            "{held:?} at {name}: {}; steps {:?}; the entry stands: {}",
            said(told),
            steps(&reached),
            state.entries() == before
        ));
        expected.push(format!(
            "{held:?} at {name}: {answer}; steps []; the entry stands: true"
        ));
        fs::remove_file(&entry).unwrap();
    }
    assert_eq!(seen, expected);
}

/// REFUSED-BY-BOOT where the state directory does not list: the admission refuses, since a listing it could
/// not make shows no aside name free of a mark, and the listing is its first read. The thread's next opens
/// are scripted to end interrupted, one more than an open retries, so the first open of the admission fails:
/// it answers that its listing failed, with every scripted interruption spent there, over a mark's name that
/// links nothing and over a stale mark, which stands with no removal begun. The admission behind it, whose
/// directory lists, removes the stale mark and admits. An admission that admits over a listing it could not
/// make fails it, and so does one that looks at the mark's name ahead of its listing, whose first open is
/// the mark's and whose answer names the read: an entry that a removal returned to the mark's name between
/// such a look and the listing would be read at neither.
#[test]
fn an_admission_that_cannot_list_its_directory_refuses_ahead_of_its_look_at_the_mark_s_name() {
    use super::held_directory::{INTERRUPTED, OPEN_RETRIES};
    let state = State::new();
    for stale in [false, true] {
        if stale {
            fs::write(state.mark(), EARLIER).unwrap();
        }
        let before = state.entries();
        INTERRUPTED.set(OPEN_RETRIES + 1);
        let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
        let unspent = INTERRUPTED.replace(0);
        assert_eq!(
            told(answer),
            "listing: Interrupted",
            "a stale mark: {stale}"
        );
        assert_eq!(unspent, 0, "a stale mark: {stale}");
        assert_eq!(steps(&reached), [], "a stale mark: {stale}");
        assert_eq!(state.entries(), before, "a stale mark: {stale}");
    }
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "ok");
    assert_eq!(state.entries(), [], "the stale mark is removed");
}

/// REFUSED-BY-BOOT on the directory's mount, for the causes that take no mount: a mount that does not read,
/// by the whole comparison, by the entry's read alone and by the directory's read alone, and a mount ID the
/// kernel does not give, by every answer and by an unsupported read of the entry alone and of the directory
/// alone. An entry is judged only as the held directory's own entry
/// on that directory's mount, so each cause refuses the start at the read, in the entry's name and by the
/// cause's own words, at the mark's name, at this process's aside name and at another process's, over another
/// boot's id and over the running boot's alike: the bytes are not what refuses. No step of a removal is
/// reached, each entry stands by its inode and its bytes, and the scripted failure of the mount's read is
/// spent at the entry. Each row with an entry also scripts a failure of the comparison that stands behind a
/// reopen of the entry, and that failure is left unspent: the admission refuses ahead of a reopen that
/// succeeds, so it reads no byte of the entry. That seam shows no attempt at a reopen that failed. With no
/// entry at any name each cause admits: a name that links nothing is no mark,
/// and the scripted failure is left unspent, since no entry's mount was compared. The first two causes are
/// scripted at two seams that stand in the held directory: the thread's next comparison of an entry's mount
/// with its directory's fails with an input/output error, and every `statx` answer on the thread lacks its
/// mount ID. Neither fails one descriptor's read alone: the first stands in the place of the whole
/// comparison, which then reads neither mount, and
/// the second fails the directory's read, which the comparison makes first and leaves at, so the entry's
/// mount is not read. The other four causes are scripted at the read itself: the
/// thread's next read of a place fails for a descriptor that is no directory,
/// the entry's, or for one that is, the directory's. The comparison reads the directory's mount first: where
/// the entry's read is the one scripted, the directory's read runs ahead of it and gives its mount ID, and
/// where the directory's is, the comparison leaves there and the entry's mount is not read. Two of them fail
/// it with an input/output error, and the admission refuses by the words of a mount that does not read. Two
/// fail it with the error of a call the kernel does not have, whose kind is the one of a missing mount ID,
/// and the admission refuses by the words of a mount ID the kernel does not give: they script the read's
/// error and no `statx` answer that lacks its mount ID. An admission
/// whose look takes the other descriptor's mount ID where one read fails passes each row of the first two
/// causes and fails each row with an entry of the other four: its look passes, and it reopens the entry and
/// spends the failure scripted behind the reopen. So does one that takes the other descriptor's mount ID
/// only where a read is unsupported, in the rows of the last two. An admission that opens an entry with no comparison of its mount
/// with the directory's fails every row
/// with an entry: over another boot's id it admits at an aside name and removes the entry at the mark's
/// name, and over the running boot's id it refuses by the bytes. So does one that takes an unread or unnamed
/// mount for a stale entry or for none, and one that reopens the entry and then gives the same refusal.
/// The two readers of tests and the lab build open the mark's name as the admission does: under each cause,
/// over either id, the read ahead of the lock fails with an error of invalid data that holds the cause's
/// words in the entry's name, and the read under the lock finds no mark of the boot. Neither reopens the
/// entry: the failure scripted behind a reopen is left unspent, within the limit stated above for that seam.
/// Under the mount that does not read, by each of its three causes, and under one descriptor's unsupported
/// read, each reader spends the scripted
/// failure of that read. The missing
/// mount ID is a mask that stands until the row ends it, and the rows record no use of it, so there they
/// tell a reader by its answers and by the reopen alone. A reader that opens the name with no comparison of
/// its mount with the directory's fails every row: it reopens the entry and spends the failure scripted
/// behind the reopen, and under the other five causes it leaves the scripted failure of the mount's read
/// unspent.
/// So does one that reads the entry and then gives the placement's refusal, and one that hands the refusal
/// on under another kind of error.
#[test]
fn an_entry_whose_mount_does_not_read_or_has_no_id_refuses_the_start_in_the_entry_s_name() {
    use super::held_directory::{UNCOMPARED, UNPLACED, UNREAD, UNREPORTED};
    /// A cause, the seam that scripts it, whether the seam is one failure that an entry's comparison
    /// spends, and the cause's words for an entry's name.
    type Cause = (&'static str, fn(), bool, fn(&str) -> String);
    /// The words of a mount that does not read, for an entry's name.
    fn unread(name: &str) -> String {
        let error = std::io::Error::from_raw_os_error(libc::EIO);
        format!("the mount of the file {name} or of its directory could not be read: {error}")
    }
    /// The words of a mount ID the kernel does not give, for an entry's name.
    fn unnamed(name: &str) -> String {
        format!("the kernel reports no mount ID for the file {name} or for its directory")
    }
    let causes: [Cause; 6] = [
        (
            "a mount that does not read",
            || UNREAD.set(Some(libc::EIO)),
            true,
            unread,
        ),
        (
            "a mount ID the kernel does not give",
            || UNREPORTED.set(libc::STATX_MNT_ID),
            false,
            unnamed,
        ),
        (
            "the entry's mount alone does not read",
            || UNPLACED.set(Some((false, libc::EIO))),
            true,
            unread,
        ),
        (
            "the directory's mount alone does not read",
            || UNPLACED.set(Some((true, libc::EIO))),
            true,
            unread,
        ),
        (
            "the entry's read alone is unsupported",
            || UNPLACED.set(Some((false, libc::ENOSYS))),
            true,
            unnamed,
        ),
        (
            "the directory's read alone is unsupported",
            || UNPLACED.set(Some((true, libc::ENOSYS))),
            true,
            unnamed,
        ),
    ];
    /// Ends the seams, and answers whether a scripted failure of a mount's read was left unspent, and
    /// whether a scripted failure of a reopened entry's comparison was.
    fn ended() -> (bool, bool) {
        UNREPORTED.set(0);
        let left = [UNREAD.take().is_some(), UNPLACED.take().is_some()];
        (left.contains(&true), UNCOMPARED.take().is_some())
    }
    let [own, other] = asides();
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for (cause, arm, once, why) in causes {
        for name in [MARK, &own, &other] {
            for held in [EARLIER, BOOT] {
                let state = State::new();
                fs::write(state.dir.join(name), held).unwrap();
                let before = state.entries();
                arm();
                UNCOMPARED.set(Some(libc::EIO));
                let (answer, reached) =
                    scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
                let (left, unopened) = ended();
                let row = format!("{cause} at {name} over {held}");
                seen.push(format!(
                    "{row}: {}; steps {:?}; a scripted failure left: {left}; no reopen of the entry: \
                     {unopened}; every entry stands: {}",
                    said(answer),
                    steps(&reached),
                    state.entries() == before
                ));
                expected.push(format!(
                    "{row}: {name}: read: {}; steps []; a scripted failure left: false; no reopen of \
                     the entry: true; every entry stands: true",
                    why(name)
                ));
            }
        }
        let state = State::new();
        arm();
        let answer = said(state.lock.admit_boot(Some(BOOT)));
        let (left, _) = ended();
        seen.push(format!(
            "{cause} with no entry: {answer}; a scripted failure left: {left}; no entry: {}",
            state.entries().is_empty()
        ));
        expected.push(format!(
            "{cause} with no entry: ok; a scripted failure left: {once}; no entry: true"
        ));
        for held in [EARLIER, BOOT] {
            let state = State::new();
            fs::write(state.mark(), held).unwrap();
            arm();
            UNCOMPARED.set(Some(libc::EIO));
            let ahead = OwnerLock::boot_mark_ahead(&state.dir, BOOT).map_or_else(
                |error| format!("{:?}: {error}", error.kind()),
                |current| format!("a mark of the boot: {current}"),
            );
            let (left_ahead, unopened_ahead) = ended();
            arm();
            UNCOMPARED.set(Some(libc::EIO));
            let under = state.lock.current_boot_mark(BOOT).is_some();
            let (left_under, unopened_under) = ended();
            let row = format!("{cause} at {MARK} over {held}, by the two readers");
            seen.push(format!(
                "{row}: ahead of the lock, {ahead}; under the lock, a mark of the boot: {under}; a \
                 scripted failure left: {left_ahead} and {left_under}; no reopen of the entry: \
                 {unopened_ahead} and {unopened_under}"
            ));
            expected.push(format!(
                "{row}: ahead of the lock, InvalidData: {}; under the lock, a mark of the boot: false; \
                 a scripted failure left: false and false; no reopen of the entry: true and true",
                why(MARK)
            ));
        }
    }
    assert_eq!(seen, expected);
}

/// The deadline of the case that mounts, and the part of it that the case keeps behind its copy's cutoff.
const DEADLINE: Duration = Duration::from_secs(60);
const STOP: Duration = Duration::from_secs(10);
/// The codes a copy exits with where a step of its own fails: the owner lock of a state directory, a
/// descriptor's mount ID, a bound file that shows on no mount of its own, and its report.
const NO_LOCK: i32 = 50;
const NO_PLACE: i32 = 51;
const NOT_COVERED: i32 = 52;
const NO_REPORT: i32 = 53;

/// The two state directories of the case that mounts, each with the name of its entry of the running boot,
/// which a file is bound over: another process's aside name, with nothing at the mark's name, and the mark's
/// own name.
const COVERED: [(&str, &str); 2] = [("aside", "cell-unstopped.4294967295.aside"), ("mark", MARK)];

/// The mount ID the kernel states for a descriptor of the entry at `path`, the `mnt_id` of its `fdinfo`: a
/// read that makes no `statx`.
fn mount_id(path: &Path) -> Result<u64, i32> {
    let held = fs::File::open(path).map_err(|_| NO_PLACE)?;
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd()));
    let info = info.map_err(|_| NO_PLACE)?;
    let id = info.lines().find_map(|line| line.strip_prefix("mnt_id:"));
    id.and_then(|id| id.trim().parse().ok()).ok_or(NO_PLACE)
}

/// Runs in a copy, in a user namespace and a mount namespace of its own: binds the file `cover` of `root`
/// over the entry of each state directory of [`COVERED`], takes the directory's owner lock behind the mount,
/// so that the lock's descriptor is opened in the namespace that holds the mount, and returns four rows for
/// each directory: whether the covering file has the directory's device number, what a read of the entry by
/// its path gives, the words of an entry on another mount with the two mount IDs the kernel states, and the
/// admission's answer. Behind those rows it returns two for the directory whose covered entry stands at the
/// mark's name: what the two readers of tests and the lab build answer there, ahead of the lock and under
/// it, in the boot whose id the covering file holds and in the boot whose id the entry under it holds.
fn judged_under_mounts(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    let cover = root.join("cover");
    let (mut rows, mut readers) = (Vec::new(), Vec::new());
    for (state, entry) in COVERED {
        let dir = root.join(state);
        mount_code(&cover, &dir.join(entry), c"", libc::MS_BIND)?;
        let lock = OwnerLock::acquire(&dir).map_err(|_| NO_LOCK)?;
        let device = |path: &Path| fs::metadata(path).map(|meta| meta.dev());
        let one = device(&cover).map_err(|_| NO_PLACE)? == device(&dir).map_err(|_| NO_PLACE)?;
        let read = fs::read(dir.join(entry)).map_err(|_| NO_PLACE)?;
        let (file, directory) = (mount_id(&dir.join(entry))?, mount_id(&dir)?);
        if file == directory {
            return Err(NOT_COVERED);
        }
        rows.extend([
            format!("{entry}: the covering file has its directory's device number: {one}"),
            format!("{entry}: a read by its path gives {}", String::from_utf8_lossy(&read)),
            format!(
                "the file {entry} stands on another mount (mount ID {file}) than its directory (mount ID \
                 {directory})"
            ),
            said(lock.admit_boot(Some(BOOT))),
        ]);
        if entry == MARK {
            for boot in [EARLIER, BOOT] {
                let ahead = OwnerLock::boot_mark_ahead(&dir, boot).map_or_else(
                    |error| format!("{:?}: {error}", error.kind()),
                    |current| format!("a mark of the boot: {current}"),
                );
                let under = lock.current_boot_mark(boot).is_some();
                readers.push(format!(
                    "{entry} read in the boot {boot}: ahead of the lock, {ahead}; under the lock, a mark \
                     of the boot: {under}"
                ));
            }
        }
    }
    rows.extend(readers);
    Ok(rows)
}

/// Writes the rows that `rows` returns for `root` to the file `report` of `root`, one a line, and returns the
/// copy's exit code.
fn reported(root: &Path, rows: fn(&Path) -> Result<Vec<String>, i32>) -> i32 {
    let rows = match rows(root) {
        Ok(rows) => rows,
        Err(code) => return code,
    };
    let report = (fs::OpenOptions::new().write(true).create_new(true))
        .mode(0o600)
        .open(root.join("report"));
    match report.and_then(|mut report| report.write_all(rows.join("\n").as_bytes())) {
        Ok(()) => 0,
        Err(_) => NO_REPORT,
    }
}

/// REFUSED-BY-BOOT on the directory's mount, over a real mount. A regular file that holds another boot's id
/// is bound over an entry that holds the running boot's, in the mount namespace of the process that starts:
/// over an entry at another process's aside name, with nothing at the mark's name, and over the mark's own
/// name. A read of either entry by its path gives the covering file's bytes, which read as a stale entry.
/// The admission refuses each start at the read, in the entry's name, as an entry on another mount than its
/// directory, with the two mount IDs the kernel states for the two descriptors. The covering file is a file
/// of the directory's own file system, so it has the directory's device number, and the mount ID alone tells
/// it from the entry. Read outside that namespace, where no mount covers them, each entry and the covering
/// file stand as they stood, by their inodes and their bytes. The rows show the refusal and the files that
/// stand, and not that the covering file was left unopened: the rows of the scripted causes hold that the
/// refusal stands ahead of a reopen. The case mounts in a user namespace and a mount
/// namespace of a copy's own: where its host refuses the user namespace, the wait for the copy fails with
/// that refusal, and where it refuses the mount, the case is not run. An admission that opens an entry with no
/// comparison of its mount with the directory's fails it: it admits the start beside the covered aside entry,
/// and at the mark's name it goes on to the removal of a stale mark, whose first look refuses the entry
/// under the step's name `look`, where the admission's own read says `read`. So does one that compares
/// device numbers. The two readers of tests and the lab build are
/// asked at the covered mark's name in two boots: the one whose id the covering file holds, in which the
/// covering file reads as a mark of the running boot, and the one whose id the entry under it holds. In
/// both the read ahead of the lock fails as the admission's read does, with an error of invalid data that
/// holds the words of an entry on another mount with the same two mount IDs, and the read under the lock
/// finds no mark of the boot. The rows show the two answers, and not that the covering file was left
/// unopened. A reader that opens the name with no comparison of its mount with the directory's fails those
/// two rows: in the covering file's boot it answers, ahead of the lock and under it, that a mark of the
/// boot stands, and in the other boot it answers ahead of the lock that none does, with no refusal. So does
/// a reader that compares device numbers, a read ahead of the lock that turns the refusal into the answer
/// that no mark of the boot stands, and one that hands the refusal on under another kind of error.
#[test]
fn a_file_mounted_over_an_entry_refuses_the_start_as_an_entry_on_another_mount() {
    run_body(
        "bind::boot_mark_tests::a_file_mounted_over_an_entry_refuses_the_start_as_an_entry_on_another_mount",
        DEADLINE,
        || {
            let owner = fs::metadata("/proc/self").unwrap().uid();
            // The guard removes the tree where the case returns or unwinds, as where the wait for the copy
            // panics. It stays in this process: the copy ends through `_exit` and drops nothing.
            let scratch = ReplayScratch::create(&states(owner), "boot-mark-mount");
            let root = scratch.path();
            let cover = root.join("cover");
            fs::write(&cover, EARLIER).unwrap();
            for (state, entry) in COVERED {
                let dir = root.join(state);
                fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
                drop(OwnerLock::acquire(&dir).unwrap());
                fs::write(dir.join(entry), BOOT).unwrap();
            }
            let standing = || {
                let entries = COVERED.map(|(state, _)| entries_of(&root.join(state)));
                (entries, inode(&cover), fs::read(&cover).unwrap())
            };
            let before = standing();
            let until = Instant::now() + (DEADLINE - STOP);
            let code = in_a_copy_by(until, || reported(root, judged_under_mounts));
            let report = fs::read_to_string(root.join("report"));
            let after = standing();
            fs::remove_dir_all(root).unwrap();
            match code {
                0 => {}
                NO_MOUNT => {
                    return not_run("this host refuses a mount in a user and mount namespace");
                }
                MOUNT_FAILED => panic!("premise: a mount fails with an error other than a refusal"),
                NO_LOCK => panic!("premise: the copy takes the owner lock of each state directory"),
                NO_PLACE => panic!("premise: an entry's device and mount ID read in the copy"),
                NOT_COVERED => panic!("premise: the bound file stands on a mount of its own"),
                NO_REPORT => panic!("premise: the copy writes its report"),
                code => panic!("the copy exited {code}"),
            }
            let report = report.expect("the copy's report");
            let seen: Vec<&str> = report.lines().collect();
            let (mut expected, mut readers) = (Vec::new(), Vec::new());
            for (at, (_, entry)) in COVERED.into_iter().enumerate() {
                let mounts = seen.get(4 * at + 2).copied().unwrap_or_default();
                expected.extend([
                    format!("{entry}: the covering file has its directory's device number: true"),
                    format!("{entry}: a read by its path gives {EARLIER}"),
                    mounts.to_owned(),
                    format!("{entry}: read: {mounts}"),
                ]);
                if entry == MARK {
                    readers.extend([EARLIER, BOOT].map(|boot| {
                        format!(
                            "{entry} read in the boot {boot}: ahead of the lock, InvalidData: {mounts}; \
                             under the lock, a mark of the boot: false"
                        )
                    }));
                }
            }
            expected.extend(readers);
            assert_eq!(
                seen, expected,
                "each start is refused at the read, in its entry's name, and neither reader takes the \
                 covering file for a mark"
            );
            assert!(
                before == after,
                "each entry and the covering file stand as they stood"
            );
        },
    );
}

/// REFUSED-BY-BOOT and CREATE-ONLY across two boots: an admission removes another boot's mark behind a look,
/// a rename aside, a look there and a synced unlink, and admits. The lay that follows writes and syncs its
/// file ahead of its link, syncs the directory behind it and looks at the name behind that sync, the mark
/// holds the boot's id in a file of mode
/// 0600 with one name, and no other entry is made. The boot's next admission is refused by that
/// mark, and the next boot's admission removes it. A lay that links ahead of its file's sync, or an
/// admission that leaves a stale mark for the lay to meet, fails it.
#[test]
fn another_boot_s_mark_is_removed_and_the_running_boot_s_mark_refuses_its_next_start() {
    let state = State::new();
    fs::write(state.mark(), EARLIER).unwrap();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.admit_boot(Some(BOOT)));
    assert_eq!(told(answer), "ok");
    assert_eq!(steps(&reached), REMOVAL);
    assert_eq!(
        state.entries(),
        [],
        "the stale mark is gone, with no entry set aside"
    );

    let (laid, reached) = scripted_run(&[], |_| {}, || state.lock.lay_boot_mark(BOOT));
    let laid = laid.expect("the name links nothing");
    assert_eq!(steps(&reached), LAY);
    let meta = fs::symlink_metadata(state.mark()).unwrap();
    assert!(meta.is_file());
    assert_eq!((meta.mode() & 0o7777, meta.nlink()), (0o600, 1));
    assert_eq!(
        state.entries(),
        [(MARK.to_owned(), meta.ino(), Some(BOOT.as_bytes().to_vec()))]
    );

    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "Current");
    drop(laid);
    assert_eq!(
        told(state.lock.admit_boot(Some(BOOT))),
        "Current",
        "a closed mark stands"
    );
    assert_eq!(
        told(state.lock.admit_boot(Some(EARLIER))),
        "ok",
        "in another boot"
    );
    assert_eq!(state.entries(), []);
}

/// CREATE-ONLY: a lay over a name that links a file, a directory or a dangling link refuses as `Taken` and
/// the entry stands by its inode and its bytes; a lay given a boot's id of no form refuses ahead of its first
/// step; and a lay whose creation, write, file sync or link fails leaves the name linking nothing. While a lay
/// writes and syncs its file and until it links it, the directory holds no entry of the lay's: the file has no
/// name. Another writer's file that reaches the name at the lay's link, behind every look a lay could make,
/// stands by its inode behind a `Taken` lay. A write that takes part of the id is followed by the rest ahead of
/// the file's sync, and one that fails behind such a part links nothing. A lay that replaces the entry at the
/// name fails it, whether it renames over the entry or looks first and then publishes by a step that replaces;
/// so do a lay that stages its file under a name and a lay that writes once and drops the count.
#[test]
fn a_lay_replaces_no_entry_and_links_nothing_behind_a_failed_step() {
    type Stand = fn(&Path);
    let state = State::new();
    let stood: [(&str, Stand); 3] = [
        ("a file", |mark| {
            fs::write(mark, "another writer's").unwrap()
        }),
        ("a directory", |mark| fs::create_dir(mark).unwrap()),
        ("a dangling link", |mark| symlink("nowhere", mark).unwrap()),
    ];
    for (what, stand) in stood {
        stand(&state.mark());
        let before = state.entries();
        assert_eq!(told(state.lock.lay_boot_mark(BOOT)), "Taken", "{what}");
        assert_eq!(state.entries(), before, "{what}");
        match fs::symlink_metadata(state.mark()).unwrap().is_dir() {
            true => fs::remove_dir(state.mark()).unwrap(),
            false => fs::remove_file(state.mark()).unwrap(),
        }
    }

    for boot in ["", "b1", "F0E1D2C3-B4A5-4968-8776-5A4B3C2D1E0F"] {
        let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lay_boot_mark(boot));
        assert_eq!(
            (told(answer).as_str(), steps(&reached)),
            ("Unformed", vec![]),
            "{boot:?}"
        );
    }
    let failed = [
        (RecordStep::Create, "creation: StorageFull"),
        (RecordStep::Write, "write: StorageFull"),
        (RecordStep::FileSync, "sync: StorageFull"),
        (RecordStep::Link, "link: StorageFull"),
    ];
    for (step, answer) in failed {
        let script = [(step, Scripted::Errno(libc::ENOSPC))];
        let (laid, _) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
        assert_eq!(told(laid), answer);
        assert_eq!(state.entries(), [], "{step:?}");
    }

    let seen = Rc::new(RefCell::new(Vec::new()));
    let (dir, saw) = (state.dir.clone(), Rc::clone(&seen));
    let looking = move |step| {
        let unlinked = [RecordStep::Write, RecordStep::FileSync, RecordStep::Link];
        if unlinked.contains(&step) {
            let names: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .filter(|name| name != "bind.lock")
                .collect();
            saw.borrow_mut().push((step, names));
        }
    };
    let (laid, _) = scripted_run(&[], looking, || state.lock.lay_boot_mark(BOOT));
    let laid = laid.expect("the name links nothing");
    let unnamed = [
        (RecordStep::Write, vec![]),
        (RecordStep::FileSync, vec![]),
        (RecordStep::Link, vec![]),
    ];
    assert_eq!(*seen.borrow(), unnamed, "the entries at each step");
    assert_eq!(told(state.lock.lift_boot_mark(laid)), "ok");

    let other = Another::new(&state);
    let arriving = other.arriving(RecordStep::Link, 1, state.mark());
    let (laid, _) = scripted_run(&[], arriving, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(
        told(laid),
        "Taken",
        "a file that reaches the name at the link"
    );
    assert_eq!(state.entries(), other.alone());
    fs::remove_file(state.mark()).unwrap();

    let script = [(RecordStep::Write, Scripted::Short(7))];
    let (laid, reached) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
    let laid = laid.expect("a write that takes seven bytes is followed by the rest");
    let written = [&LAY[..2], &LAY[1..]].concat();
    assert_eq!(steps(&reached), written, "two writes ahead of the sync");
    assert_eq!(fs::read(state.mark()).unwrap(), BOOT.as_bytes());
    assert_eq!(told(state.lock.lift_boot_mark(laid)), "ok");
    let script = [
        (RecordStep::Write, Scripted::Short(7)),
        (RecordStep::Write, Scripted::Errno(libc::ENOSPC)),
    ];
    let (laid, reached) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(told(laid), "write: StorageFull");
    assert_eq!(steps(&reached), [&LAY[..2], &LAY[1..2]].concat());
    assert_eq!(state.entries(), []);
}

/// CREATE-ONLY: a lay whose directory sync fails behind its link, or whose directory cannot be opened for that
/// sync, reports that sync and removes the mark it linked by a removal's own steps (a look, a rename aside, a
/// look there and a synced unlink), so the start it refuses, which took no device, leaves no mark that would
/// refuse the boot's later starts. Where another writer's file reaches the name at the failing sync, the
/// cleanup's look finds it and it stands, by its inode, and refuses the boot's next admission. Where the
/// cleanup fails too, the lay still reports its own sync: a cleanup that cannot rename the mark aside leaves
/// it at its name, which refuses the next admission, and one that cannot unlink it leaves it at the process's
/// name, which refuses the next admission as well, in that entry's name: an admission cannot tell it from
/// another writer's mark that a failed return left there. A lay that leaves its mark behind the failed sync
/// fails it, and so do a cleanup that unlinks the mark's name with no look or with no sync, a lay that reports
/// its cleanup's error in the place of its sync's, and an admission that reads the mark's name alone.
#[test]
fn a_lay_whose_directory_sync_fails_removes_the_mark_it_linked() {
    let state = State::new();
    for (failed, ahead) in [
        (RecordStep::DirectorySync, 6),
        (RecordStep::DirectoryOpen, 5),
    ] {
        let script = [(failed, Scripted::Errno(libc::ENOSPC))];
        let (laid, reached) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
        assert_eq!(told(laid), "directory sync: StorageFull", "{failed:?}");
        assert_eq!(
            steps(&reached),
            [&LAY[..ahead], &REMOVAL[..]].concat(),
            "{failed:?}"
        );
        assert_eq!(state.entries(), [], "{failed:?}");
        assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "ok", "{failed:?}");
    }

    let other = Another::new(&state);
    let arriving = other.arriving(RecordStep::DirectorySync, 1, state.mark());
    let script = [(RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC))];
    let (laid, reached) = scripted_run(&script, arriving, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(told(laid), "directory sync: StorageFull");
    assert_eq!(
        steps(&reached),
        [&LAY[..6], &REMOVAL[..1]].concat(),
        "the cleanup looks at the name and no more"
    );
    assert_eq!(state.entries(), other.alone(), "the other writer's file");
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "Current");
    fs::remove_file(state.mark()).unwrap();

    let set_aside = format!("{MARK}.{}.aside", std::process::id());
    let aside_refused = format!("Aside({set_aside:?}, Current)");
    for (failed, stands, next) in [
        (RecordStep::Rename, MARK, "Current"),
        (
            RecordStep::Unlink,
            set_aside.as_str(),
            aside_refused.as_str(),
        ),
    ] {
        let script = [
            (RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC)),
            (failed, Scripted::Errno(libc::EACCES)),
        ];
        let (laid, _) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
        assert_eq!(told(laid), "directory sync: StorageFull", "{failed:?}");
        let entries: Vec<_> = (state.entries().into_iter())
            .map(|(name, _, bytes)| (name, bytes))
            .collect();
        assert_eq!(
            entries,
            [(stands.to_owned(), Some(BOOT.as_bytes().to_vec()))],
            "{failed:?}"
        );
        assert_eq!(told(state.lock.admit_boot(Some(BOOT))), next, "{failed:?}");
        fs::remove_file(state.dir.join(stands)).unwrap();
    }
}

/// An answer as [`said`] gives it, with the kind of a failed step's error ahead of the refusal's text.
fn said_with_kind<T>(answer: Result<T, BootMarkRefusal>) -> String {
    let kind = match &answer {
        Err(BootMarkRefusal::Step(_, error)) => format!("{:?}: ", error.kind()),
        _ => String::new(),
    };
    kind + &said(answer)
}

/// CREATE-ONLY behind the directory's sync: a lay answers that the mark stands only where the name still links
/// the file it laid. Where another writer takes the entry from the name at the lay's directory sync, the lay
/// refuses at its look and leaves no entry; where another writer renames its own file onto the name there, the
/// lay refuses as `Displaced`, that file stands by its inode and its bytes, and the boot's next admission is
/// refused by it. A lay that answers behind its directory sync with no look at the name fails both. The look
/// holds the entry to the directory's mount: where the mount of the entry does not read at the look, and
/// where the kernel gives no mount ID for it, the lay refuses at its look by an error of invalid data that
/// holds the cause's words in the entry's name and spends the scripted failure of the mount's read. Behind
/// one read that failed the lay removes the mark it linked by a removal's own steps. Where every
/// `statx` answer lacks its mount ID, the cleanup's look, which holds the entry to the directory's mount
/// as the lay's does, fails as the lay's did: the cleanup ends at that look, and the laid mark stands at its
/// name. That mask is set at the lay's directory sync, behind the lock's acquisition: it scripts reads
/// that fail behind a held lock, and it stands for no kernel that gives no mount ID, on which the lock's
/// acquisition fails ahead of every lay. Two causes are scripted at two seams that stand in the
/// held directory: the thread's next comparison of an entry's mount with its directory's fails with an
/// input/output error, and every `statx` answer on the thread lacks its mount ID. Neither fails one
/// descriptor's read alone: the first stands in for the whole comparison, and the second fails the
/// directory's read first. Two further causes are scripted at the read itself: the thread's next read of a
/// place fails with an input/output error for the entry's descriptor alone, or for the directory's alone,
/// and the lay refuses and cleans up as under the first cause. A look that takes the other descriptor's
/// mount ID where one read fails passes the first two rows and fails these two: it answers that the mark
/// stands. Two more fail one descriptor's read alone with the error of a call the kernel does not have,
/// whose kind is the one of a missing mount ID: the lay refuses by the words of a mount ID the kernel does
/// not give, the scripted failure is spent at its look, and its cleanup, whose looks then read both mounts,
/// removes the mark. A look that takes the other descriptor's mount ID only where a read is unsupported
/// fails these two. A look by device and inode alone fails every row: it reads no mount, answers that
/// the mark stands and leaves the scripted failure unspent. A look that takes two missing mount IDs for one
/// mount fails the second. A lay that hands the refusal on under another kind of error fails each, and so
/// does a lay that refuses and leaves its mark behind one read that failed. A cleanup that looks by
/// device and inode fails the second row: it removes the mark under a mount ID that it cannot read. Where
/// the comparison is scripted to answer two different
/// mount IDs, the lay refuses at its look as an entry on another mount, with those IDs, reaches no step of a
/// removal, and the laid entry stands at the name. That row rests on a scripted answer of the comparison and
/// binds no file. A lay that runs its cleanup there fails it: the cleanup's looks read the two mount IDs
/// anew and find the laid file on the directory's mount, and the cleanup removes it. Two rows act behind
/// the look's pin of the name. Where the look pins another
/// writer's file and the laid file is back at the name behind that pin, the lay refuses as `Displaced`,
/// removes the mark it laid by a removal's own steps, and the boot's next start is admitted: a lay that makes
/// no cleanup behind `Displaced` leaves its mark and fails the row. Where the mark is unlinked behind the
/// pin, the entry the look pinned is the laid file and that file has no link left at the comparison: the lay
/// refuses as `Unlinked`, in words that say the laid file has no link left and name no other file, and its
/// cleanup finds a name that links nothing. A look that holds no link count answers that the mark stands
/// and fails the row, and so does a lay that tells the two refusals as one, by the variant and by the words. The row above of
/// a file renamed onto the name holds the order of the look's two questions: the laid file has lost its
/// last link there as well, and the lay answers `Displaced`, since another file stands at the name; a look
/// that reads the link count first answers `Unlinked` and fails it.
#[test]
fn a_lay_answers_only_where_its_file_stands_at_the_name_behind_the_directory_s_sync() {
    use super::held_directory::{MOUNTED, PINNED, UNPLACED, UNREAD, UNREPORTED};
    let state = State::new();
    let mark = state.mark();
    let taken = at_step(RecordStep::DirectorySync, 1, move || {
        fs::remove_file(&mark).unwrap()
    });
    let (laid, reached) = scripted_run(&[], taken, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(told(laid), "look: NotFound");
    let unlaid = [
        RecordStep::Probe,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    assert_eq!(steps(&reached), [&LAY[..], &unlaid[..]].concat());
    assert_eq!(state.entries(), []);

    let other = state.dir.join("another");
    fs::write(&other, BOOT).unwrap();
    let arrived = inode(&other);
    let mark = state.mark();
    let replaced = at_step(RecordStep::DirectorySync, 1, move || {
        fs::rename(&other, &mark).unwrap()
    });
    let (laid, _) = scripted_run(&[], replaced, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(told(laid), "Displaced");
    assert_eq!(
        state.entries(),
        [(MARK.to_owned(), arrived, Some(BOOT.as_bytes().to_vec()))],
        "the other writer's file"
    );
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "Current");

    let unread = std::io::Error::from_raw_os_error(libc::EIO);
    // Each cause with whether the lay's cleanup, a removal whose looks read the entry's mount as the lay's
    // look does, removes the laid mark: a scripted failure of one read is spent by the lay's look, and the
    // mask stands through the cleanup.
    let unread =
        format!("the mount of the file {MARK} or of its directory could not be read: {unread}");
    let unnamed =
        format!("the kernel reports no mount ID for the file {MARK} or for its directory");
    let unheld: [(fn(), String, bool); 6] = [
        (|| UNREAD.set(Some(libc::EIO)), unread.clone(), true),
        (
            || UNREPORTED.set(libc::STATX_MNT_ID),
            unnamed.clone(),
            false,
        ),
        (
            || UNPLACED.set(Some((false, libc::EIO))),
            unread.clone(),
            true,
        ),
        (|| UNPLACED.set(Some((true, libc::EIO))), unread, true),
        (
            || UNPLACED.set(Some((false, libc::ENOSYS))),
            unnamed.clone(),
            true,
        ),
        (|| UNPLACED.set(Some((true, libc::ENOSYS))), unnamed, true),
    ];
    for (arm, why, cleaned) in unheld {
        let state = State::new();
        let armed = at_step(RecordStep::DirectorySync, 1, arm);
        let (laid, reached) = scripted_run(&[], armed, || state.lock.lay_boot_mark(BOOT));
        UNREPORTED.set(0);
        let left = [UNREAD.take().is_some(), UNPLACED.take().is_some()].contains(&true);
        assert_eq!(
            (said_with_kind(laid), left),
            (format!("InvalidData: {MARK}: look: {why}"), false),
            "the answer, and whether a scripted failure of the mount's read was left"
        );
        let (removal, stands) = match cleaned {
            true => (&REMOVAL[..], vec![]),
            false => (
                &REMOVAL[..1],
                vec![(MARK.to_owned(), Some(BOOT.as_bytes().to_vec()))],
            ),
        };
        assert_eq!(steps(&reached), [&LAY[..], removal].concat(), "{why}");
        let entries: Vec<_> = (state.entries().into_iter())
            .map(|(name, _, bytes)| (name, bytes))
            .collect();
        assert_eq!(entries, stands, "{why}");
    }

    let state = State::new();
    let elsewhere = at_step(RecordStep::DirectorySync, 1, || MOUNTED.set(Some((7, 3))));
    let (laid, reached) = scripted_run(&[], elsewhere, || state.lock.lay_boot_mark(BOOT));
    let left = MOUNTED.take().is_some();
    let on_another = format!(
        "InvalidData: {MARK}: look: the file {MARK} stands on another mount (mount ID 7) than its directory \
         (mount ID 3)"
    );
    assert_eq!(
        (said_with_kind(laid), left),
        (on_another, false),
        "the answer, and whether the scripted answer of the comparison was left"
    );
    assert_eq!(steps(&reached), LAY, "no step of a removal");
    let laid = inode(&state.mark());
    assert_eq!(
        state.entries(),
        [(MARK.to_owned(), laid, Some(BOOT.as_bytes().to_vec()))],
        "the laid entry stands at the name"
    );

    let state = State::new();
    let (mark, saved) = (state.mark(), state.dir.join("saved"));
    let returned = at_step(RecordStep::DirectorySync, 1, move || {
        fs::rename(&mark, &saved).unwrap();
        fs::write(&mark, BOOT).unwrap();
        let (saved, mark) = (saved.clone(), mark.clone());
        PINNED.set(Some(Box::new(move || fs::rename(&saved, &mark).unwrap())));
    });
    let (laid, reached) = scripted_run(&[], returned, || state.lock.lay_boot_mark(BOOT));
    let left = PINNED.take().is_some();
    assert_eq!(
        (told(laid).as_str(), left),
        ("Displaced", false),
        "the answer, and whether the action behind the pin was left"
    );
    assert_eq!(steps(&reached), [&LAY[..], &REMOVAL[..]].concat());
    assert_eq!(state.entries(), [], "the laid mark is removed");
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "ok");

    let state = State::new();
    let mark = state.mark();
    let unlinked = at_step(RecordStep::DirectorySync, 1, move || {
        let mark = mark.clone();
        PINNED.set(Some(Box::new(move || fs::remove_file(&mark).unwrap())));
    });
    let (laid, reached) = scripted_run(&[], unlinked, || state.lock.lay_boot_mark(BOOT));
    let left = PINNED.take().is_some();
    assert!(
        matches!(laid, Err(BootMarkRefusal::Unlinked)),
        "the refusal's variant: {laid:?}"
    );
    assert_eq!(
        (said(laid), left),
        (
            format!("{MARK}: the file this process laid has no link left at its name"),
            false
        ),
        "the answer, and whether the action behind the pin was left"
    );
    assert_eq!(steps(&reached), [&LAY[..], &unlaid[..]].concat());
    assert_eq!(state.entries(), [], "no entry is left");
}

/// Binds the file `probe` of `root`, which it makes, over itself: a copy's first act behind its namespaces,
/// ahead of every lock, lay, admission and removal of its case, which asks the kernel for a mount and calls
/// nothing the case tests. Its refusal alone is the case's not-run path.
fn probed(root: &Path) -> Result<(), i32> {
    let probe = root.join("probe");
    fs::write(&probe, "").map_err(|_| NO_PLACE)?;
    mount_code(&probe, &probe, c"", libc::MS_BIND)
}

/// The name the case of a covered lay moves the laid entry to: no name of the form a removal sets the mark
/// aside to, so no admission lists it.
const LAID: &str = "laid";

/// The two state directories of the case of a covered lay, each with whether its hook binds the laid file
/// itself over the mark's name. In `bound` the hook moves the laid entry to [`LAID`], puts a file that holds
/// another boot's id at the mark's name and binds the laid file over that name. In `covered` it binds the
/// file `cover` of the case's root, which holds another boot's id, over the laid entry, which stays.
const LAYS: [(&str, bool); 2] = [("bound", true), ("covered", false)];

/// Runs in a copy, in a user namespace and a mount namespace of its own, behind the copy's probe
/// ([`probed`]). For each state directory of
/// [`LAYS`] it takes the directory's owner lock, so that the lock's descriptor is opened in the namespace
/// that holds the mount, and lays a mark there; at the lay's directory sync, behind its link and ahead of its
/// look, a hook makes the directory's bind. Returns five rows for each directory: the premise of what the
/// mark's name resolves to under the bind, the words of an entry on another mount with the two mount IDs the
/// kernel states, the lay's answer with the kind of its error, the steps the lay reached, and the
/// directory's entries as the hook left them ahead of the bind.
fn laid_under_mounts(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    probed(root)?;
    let cover = root.join("cover");
    let place = |path: &Path| {
        let meta = fs::metadata(path).map_err(|_| NO_PLACE)?;
        Ok::<_, i32>((meta.dev(), meta.ino()))
    };
    let mut rows = Vec::new();
    for (state, own) in LAYS {
        let dir = root.join(state);
        let lock = OwnerLock::acquire(&dir).map_err(|_| NO_LOCK)?;
        let mark = dir.join(MARK);
        let bound = if own { dir.join(LAID) } else { cover.clone() };
        let stood = Rc::new(RefCell::new(Err(NOT_COVERED)));
        let (stands, at, over, from) =
            (Rc::clone(&stood), dir.clone(), mark.clone(), bound.clone());
        let binding = at_step(RecordStep::DirectorySync, 1, move || {
            let replaced = match own {
                true => fs::rename(&over, &from).and_then(|()| fs::write(&over, EARLIER)),
                false => Ok(()),
            };
            *stands.borrow_mut() = match replaced {
                Ok(()) => {
                    let entries = entries_of(&at);
                    // The copy's probe made a bind ahead of this one, inside no lay: a refusal here is
                    // no host that mounts nothing.
                    let bound = mount_code(&from, &over, c"", libc::MS_BIND);
                    bound.map(|()| entries).map_err(|_| NOT_COVERED)
                }
                Err(_) => Err(NO_PLACE),
            };
        });
        let (answer, reached) = scripted_run(&[], binding, || lock.lay_boot_mark(BOOT));
        let entries = stood.replace(Err(NOT_COVERED))?;
        let (named, source) = (place(&mark)?, place(&bound)?);
        let premise = if own {
            format!("the laid file's device and inode: {}", named == source)
        } else {
            let laid =
                (entries.iter()).find_map(|(name, inode, _)| (name == MARK).then_some(*inode));
            let other = laid.is_some_and(|laid| laid != named.1);
            format!(
                "the covering file, of the directory's device and another inode than the laid file's: {}",
                named == source && other && named.0 == place(&dir)?.0
            )
        };
        let (file, directory) = (mount_id(&mark)?, mount_id(&dir)?);
        if file == directory {
            return Err(NOT_COVERED);
        }
        rows.extend([
            format!("premise: {MARK} of {state} resolves to {premise}"),
            format!(
                "the file {MARK} stands on another mount (mount ID {file}) than its directory (mount ID \
                 {directory})"
            ),
            said_with_kind(answer),
            format!("{:?}", steps(&reached)),
            format!("{entries:?}"),
        ]);
    }
    Ok(rows)
}

/// CREATE-ONLY behind the directory's sync, over a real mount, in two state directories. In each, between a
/// lay's link and its look, in the mount namespace of the process that lays, another writer binds a file
/// over the mark's name. In the first it moves the laid entry to another name, puts a file that holds
/// another boot's id at the mark's name and binds the laid file over that name: the mark's name then
/// resolves to the laid file's device and inode, so a look by device and inode passes, while the directory's
/// own entry is the other file, which reads as a stale mark once the mount is gone. In the second it binds a
/// file of the directory's own file system, which holds another boot's id, over the laid entry, which stays:
/// the covering file has the directory's device number, and the mount ID alone tells it from the entry. Each
/// lay refuses at its look, in the mark's name, by an error of invalid data, as an entry on another mount
/// than its directory, with the two mount IDs the kernel states for the two descriptors, and reaches no step
/// of a removal behind that look. Read outside that namespace, where no mount covers them, each directory's
/// entries stand as the writer left them, by their inodes and their bytes, and so does the covering file of
/// the second. The case mounts in a user namespace and a mount namespace of a copy's own: where its host
/// refuses the user namespace, the wait for the copy fails with that refusal. Where the host refuses the
/// copy's first bind, of a scratch file over itself and ahead of every lock and lay, the case is not run,
/// and a later bind that is refused fails it. A lay that looks by device and inode fails it: in the first
/// directory it
/// answers that the mark stands, and in the second it refuses as `Displaced`. So does a look that compares
/// device and inode ahead of the mount, by the second directory's answer, and a lay that runs a removal
/// under the cover, by the rows of the steps.
#[test]
fn a_lay_whose_file_is_bound_over_its_replaced_name_is_refused_at_its_look() {
    run_body(
        "bind::boot_mark_tests::a_lay_whose_file_is_bound_over_its_replaced_name_is_refused_at_its_look",
        DEADLINE,
        || {
            let owner = fs::metadata("/proc/self").unwrap().uid();
            // The guard removes the tree where the case returns or unwinds, as where the wait for the copy
            // panics. It stays in this process: the copy ends through `_exit` and drops nothing.
            let scratch = ReplayScratch::create(&states(owner), "boot-mark-lay-bound");
            let root = scratch.path();
            let cover = root.join("cover");
            fs::write(&cover, EARLIER).unwrap();
            for (state, _) in LAYS {
                let dir = root.join(state);
                fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
                drop(OwnerLock::acquire(&dir).unwrap());
            }
            let covering = || (inode(&cover), fs::read(&cover).unwrap());
            let before = covering();
            let until = Instant::now() + (DEADLINE - STOP);
            let code = in_a_copy_by(until, || reported(root, laid_under_mounts));
            let report = fs::read_to_string(root.join("report"));
            let after = LAYS.map(|(state, _)| entries_of(&root.join(state)));
            let covered = covering();
            fs::remove_dir_all(root).unwrap();
            match code {
                0 => {}
                NO_MOUNT => {
                    return not_run("this host refuses a mount in a user and mount namespace");
                }
                MOUNT_FAILED => panic!("premise: a mount fails with an error other than a refusal"),
                NO_LOCK => panic!("premise: the copy takes the owner lock of each state directory"),
                NO_PLACE => panic!("premise: the copy moves the laid entry and reads each place"),
                NOT_COVERED => panic!("premise: a file is bound over the mark's name"),
                NO_REPORT => panic!("premise: the copy writes its report"),
                code => panic!("the copy exited {code}"),
            }
            let report = report.expect("the copy's report");
            let seen: Vec<&str> = report.lines().collect();
            let mut expected = Vec::new();
            for (at, (state, own)) in LAYS.into_iter().enumerate() {
                let mounts = seen.get(5 * at + 1).copied().unwrap_or_default();
                let resolved = match own {
                    true => "the laid file's device and inode",
                    false => {
                        "the covering file, of the directory's device and another inode than the laid \
                         file's"
                    }
                };
                expected.extend([
                    format!("premise: {MARK} of {state} resolves to {resolved}: true"),
                    mounts.to_owned(),
                    format!("InvalidData: {MARK}: look: {mounts}"),
                    format!("{LAY:?}"),
                    format!("{:?}", after[at]),
                ]);
            }
            assert_eq!(
                seen, expected,
                "each lay is refused at its look and reaches no step of a removal, and each directory's \
                 entries stand"
            );
            let held = after.each_ref().map(|entries| {
                (entries.iter())
                    .map(|(name, _, bytes)| (name.as_str(), bytes.as_deref()))
                    .collect::<Vec<_>>()
            });
            assert_eq!(
                held,
                [
                    vec![
                        (MARK, Some(EARLIER.as_bytes())),
                        (LAID, Some(BOOT.as_bytes()))
                    ],
                    vec![(MARK, Some(BOOT.as_bytes()))]
                ],
                "the other file at the mark's name with the laid file beside it, and the laid mark alone"
            );
            assert!(before == covered, "the covering file stands as it stood");
        },
    );
}

/// REMOVES-ITS-FILE: a lift removes the mark its lay wrote, behind a look, a rename aside, a look there and a
/// synced unlink, and leaves no entry. Where another writer's file holds the name at the lift, with the same
/// bytes, the lift refuses as `Displaced` and that file stands; where the name links nothing the lift ends
/// behind a directory sync; where the mark is unlinked behind the pin of the lift's first look, the lift
/// takes the pinned entry for its file, finds nothing to rename and ends behind a directory sync as well,
/// since a removal's look at the mark's name acts on the identity alone, whatever link count it reads; and
/// where an entry stands at the process's name the lift
/// refuses at its rename
/// and both entries stand. Both then refuse the boot's next admission, the mark by the running boot's id and
/// the entry at the process's name by the bytes of no id it holds, and the admission tells the entry's
/// refusal, in the entry's name. The case shows which of the two refusals is told, and nothing of the order
/// of the admission's reads. A lift that tells its mark by the bytes at the name fails it, and so does an
/// admission that answers for the mark's name where an entry at an aside name refuses too. A lift that takes
/// its own file with no link left for another file fails the row of the pin: it refuses as `Displaced`
/// over a name that links nothing.
#[test]
fn a_lift_removes_the_file_its_lay_wrote_and_leaves_another_writer_s() {
    use super::held_directory::PINNED;
    let state = State::new();
    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lift_boot_mark(laid));
    assert_eq!(told(answer), "ok");
    assert_eq!(steps(&reached), REMOVAL);
    assert_eq!(state.entries(), []);

    // Another writer's file of the same bytes, placed while the laid file is still open, so the two differ
    // by their inodes.
    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    let own = inode(&state.mark());
    fs::remove_file(state.mark()).unwrap();
    fs::write(state.mark(), BOOT).unwrap();
    let before = state.entries();
    assert_ne!(before[0].1, own);
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lift_boot_mark(laid));
    assert_eq!(told(answer), "Displaced");
    assert_eq!(
        steps(&reached),
        [RecordStep::Probe],
        "the name is looked at and no more"
    );
    assert_eq!(state.entries(), before);
    fs::remove_file(state.mark()).unwrap();

    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    fs::remove_file(state.mark()).unwrap();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lift_boot_mark(laid));
    assert_eq!(told(answer), "ok", "a name that links nothing");
    let synced = [
        RecordStep::Probe,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    assert_eq!(steps(&reached), synced);

    // The mark is unlinked behind the pin of the lift's first look: the entry the look pinned is the lift's
    // file, which has no link left, the rename finds a name that links nothing, and the lift ends behind a
    // directory sync.
    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    let mark = state.mark();
    PINNED.set(Some(Box::new(move || fs::remove_file(&mark).unwrap())));
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lift_boot_mark(laid));
    let left = PINNED.take().is_some();
    assert_eq!(
        (told(answer).as_str(), left),
        ("ok", false),
        "a mark unlinked behind the look's pin, and whether the action behind the pin was left"
    );
    let gone = [
        RecordStep::Probe,
        RecordStep::Rename,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    assert_eq!(steps(&reached), gone);
    assert_eq!(state.entries(), []);

    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    fs::write(aside(&state), "an entry at the process's name").unwrap();
    let before = state.entries();
    assert_eq!(
        told(state.lock.lift_boot_mark(laid)),
        "rename aside: AlreadyExists"
    );
    assert_eq!(state.entries(), before);
    let own = aside(&state).file_name().unwrap().to_owned();
    assert_eq!(
        told(state.lock.admit_boot(Some(BOOT))),
        format!("Aside({own:?}, Malformed)")
    );
    assert_eq!(state.entries(), before);
}

/// REMOVES-ITS-FILE in the window between a removal's look and its rename: another writer puts its own mark of
/// the running boot at the name in the place of the laid one, as the measurement cell's owner lodges its mark
/// ahead of its attach. The lift's rename takes that mark aside, its look there reads another file than
/// the one it laid, and it renames the mark back, syncs the directory and refuses as `Displaced`: the file
/// that writer made stands at the mark's name, by the inode it had ahead of the run, no entry stands at the
/// process's name, and the boot's next admission is refused. An admission's removal of a stale mark holds the
/// same against a writer that replaces the stale mark behind the admission's read. A removal that unlinks the
/// mark's name behind its look fails both, and so does a return that puts a copy of the bytes at the name in
/// the place of the file it took.
#[test]
fn a_mark_that_reaches_the_name_behind_a_removal_s_look_is_put_back() {
    let state = State::new();

    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    let other = Another::new(&state);
    let arriving = other.arriving(RecordStep::Rename, 1, state.mark());
    let (answer, reached) = scripted_run(&[], arriving, || state.lock.lift_boot_mark(laid));
    assert_eq!(told(answer), "Displaced");
    assert_eq!(steps(&reached), RETURN);
    assert_eq!(
        state.entries(),
        other.alone(),
        "the other writer's file at the mark's name, and no entry at the process's"
    );
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "Current");
    fs::remove_file(state.mark()).unwrap();

    fs::write(state.mark(), EARLIER).unwrap();
    let other = Another::new(&state);
    let arriving = other.arriving(RecordStep::Rename, 1, state.mark());
    let (answer, reached) = scripted_run(&[], arriving, || state.lock.admit_boot(Some(BOOT)));
    assert_eq!(told(answer), "Displaced");
    assert_eq!(steps(&reached), RETURN);
    assert_eq!(
        state.entries(),
        other.alone(),
        "the other writer's file at the mark's name, and no entry at the process's"
    );
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "Current");
}

/// REFUSED-BY-BOOT at a removal's second read: a writer changes the stale mark's bytes in place behind the
/// admission's read, here at the removal's first rename, so the inode stays the one the admission read and the
/// look at the process's name finds the removal's own file. The second read finds the running boot's id, or an
/// id with a byte behind it, and the entry is renamed back, the directory is synced and the admission refuses
/// as `Current`, or as `Malformed`: the mark stands at its name by its inode with the bytes the writer left, and
/// no entry stands at the process's name. A removal that unlinks the file it read by its inode alone fails it.
#[test]
fn a_stale_mark_rewritten_in_place_behind_the_admission_s_read_stands() {
    /// At the first rename of the run, writes `bytes` over the start of the file at `mark`, which it neither
    /// truncates nor replaces.
    fn rewriting(mark: PathBuf, bytes: &'static str) -> impl FnMut(RecordStep) + 'static {
        let mut written = false;
        move |step| {
            if step == RecordStep::Rename && !written {
                written = true;
                let mut file = fs::OpenOptions::new().write(true).open(&mark).unwrap();
                file.write_all(bytes.as_bytes()).unwrap();
            }
        }
    }
    let state = State::new();
    let rewritten = [
        (BOOT, "Current"),
        ("f0e1d2c3-b4a5-4968-8776-5a4b3c2d1e0f\n", "Malformed"),
    ];
    for (bytes, refusal) in rewritten {
        fs::write(state.mark(), EARLIER).unwrap();
        let stale = inode(&state.mark());
        let (answer, reached) = scripted_run(&[], rewriting(state.mark(), bytes), || {
            state.lock.admit_boot(Some(BOOT))
        });
        assert_eq!(told(answer), refusal, "{bytes:?}");
        assert_eq!(steps(&reached), RETURN, "{bytes:?}");
        assert_eq!(
            state.entries(),
            [(MARK.to_owned(), stale, Some(bytes.as_bytes().to_vec()))],
            "{bytes:?}: the same file at the mark's name, and no entry at the process's"
        );
        fs::remove_file(state.mark()).unwrap();
    }
}

/// CREATE-ONLY under a process mask that takes the owner's own bits: the mark's mode is set on the file itself,
/// so a lay under the mask 0777 leaves a mark of mode 0600, which the next boot's admission reads as stale and
/// removes. The mask is the process's, so the case runs in a child of its own. A lay that leaves the mode to
/// the mask fails it: the mark has no mode bit, as the plain file made beside it shows, and its owner's
/// admission in the next boot cannot read it.
#[test]
fn a_lay_under_a_mask_that_takes_the_owner_s_bits_leaves_a_mark_its_owner_reads() {
    crate::exact_child::run(
        "bind::boot_mark_tests::a_lay_under_a_mask_that_takes_the_owner_s_bits_leaves_a_mark_its_owner_reads",
        std::time::Duration::from_secs(60),
        || {
            let state = State::new();
            let plain = state.dir.join("plain");
            // SAFETY: `umask` reads no memory, and the child runs this one test, so no other sees the changed mask.
            let before = unsafe { libc::umask(0o777) };
            let made = (fs::OpenOptions::new().write(true).create_new(true))
                .mode(0o600)
                .open(&plain)
                .and_then(|file| file.metadata())
                .map(|meta| meta.mode() & 0o7777);
            let laid = state.lock.lay_boot_mark(BOOT);
            // SAFETY: `umask` takes `before` by value and restores the mask in effect before `umask(0o777)`.
            unsafe { libc::umask(before) };
            assert_eq!(
                made.ok(),
                Some(0),
                "premise: a plain create of mode 0600 under the mask 0777 has no mode bit"
            );
            fs::remove_file(&plain).unwrap();
            drop(laid.expect("a lay under the mask"));
            let mode = fs::symlink_metadata(state.mark()).unwrap().mode() & 0o7777;
            assert_eq!(mode, 0o600, "the mark's mode");
            assert_eq!(
                told(state.lock.admit_boot(Some(EARLIER))),
                "ok",
                "the next boot's admission reads the mark and removes it"
            );
            assert_eq!(state.entries(), []);
        },
    );
}

/// REMOVES-ITS-FILE where a step of a removal fails or the mark's name is taken again ahead of the return,
/// for a lift and for an admission's removal of a stale mark alike:
///
/// - Another writer's mark reaches the name behind the removal's look and a third writer's entry takes the
///   name ahead of the return. The return replaces nothing and refuses as `return: AlreadyExists`: the third
///   writer's entry stands at the mark's name, and the other writer's file at the process's name by its inode.
///   Both refuse the boot's next admission, and the refusal it tells is the one of the entry at the process's
///   name, in that name, as a mark of the running boot, and not the one of the third writer's bytes of no id
///   at the mark's name; both entries stand as they stood. The case shows which of the two refusals is told,
///   and nothing of the order of the admission's reads.
/// - The look at the process's name fails over another writer's mark. The mark is renamed back, the directory
///   is synced and the look's error is the refusal.
/// - The unlink fails. The removal's own file stays at the process's name, and the unlink's error is the
///   refusal. The boot's next admission refuses a lift's file there, which holds the running boot's id, in
///   that entry's name, and admits beside a stale mark's file, which stays.
/// - The directory sync behind the unlink fails. The file is gone and the sync's error is the refusal.
/// - The removal's first look, at the mark's name, fails. The removal ends there with the look's error, and
///   the mark stands at its name as it stood.
/// - The directory sync behind a return fails, over another writer's mark that was put back. That sync's
///   error is the refusal, in the place of `Displaced`, and the mark stands at the mark's name.
/// - The removal's file loses its link behind the pin of the look at the process's name. The look finds the
///   removal's file with no link left, and the removal makes no unlink and no return and looks at that name
///   once more. The count the look reads is the file's over all its names, and each row gives the removal's
///   file one name: no row gives it a second link, which would hide the loss of its name from the look.
///   Where the name links nothing, it ends behind a directory sync with `ok`. Where another
///   writer's mark of the running boot stands there, it refuses as `Displaced` in the process's name, by
///   its printed words, that mark stands at the process's name by its inode and its bytes, and the boot's
///   next admission is refused by it in that name. Where the look that follows fails, by a raw errno with
///   no entry at the name or by finding that mark on another
///   mount, by the comparison's scripted answer at that look alone, the removal refuses with the look's
///   words, told in the process's name, behind no rename, no unlink and no directory sync, and the mark
///   stands at
///   the process's name by its inode and its bytes; the row holds that the answer was spent. Where the name
///   links nothing and the directory's sync fails, the sync's error is the refusal. Each row holds that the
///   action behind the pin ran. Where the first look there reads a link count of 0 by the look's scripted
///   count while the name still resolves, the look that follows finds the removal's own file once more with
///   no link left, which shows no end, and the removal looks again. Where the entry is unlinked behind
///   that second look's pin, the third finds a name that links nothing and the removal ends `ok` behind the
///   directory's sync. Where another writer's mark is renamed over the name behind that pin, the third
///   finds it and the removal refuses as `Displaced` in the process's name; the mark stays and refuses the
///   boot's next admission. Where every look reads a scripted count of 0, the removal makes thirty-two looks
///   behind the first and refuses in the process's name, by the words of a file with no link left whose
///   name still resolves, behind no return, no unlink and no directory sync, with its file where it stood.
/// - A look finds the entry on another mount, by the comparison's scripted answer of two mount IDs. The
///   rows bind no file: the case of a removal under a mount holds the kernel's part. At the mark's name the
///   removal ends at that look, with the look's words in the mark's name, and the mark stands at its name.
///   At the process's name, over the removal's own file and over another writer's mark that reached the
///   mark's name behind the first look, the entry is renamed back, the directory is synced, and the look's
///   words in the process's name are the refusal. There the answer is scripted at the second look alone,
///   and each row holds that it was spent, so that look reads the entry's mount anew.
///
/// A return by a rename that replaces, an unlink behind a failed look, an `ok` over a failed unlink or a
/// failed sync, a removal that goes on behind a failed first look, and a dropped error of the sync behind a
/// return each fail it. So does a removal that unlinks the process's name behind a look that found its
/// file with no link left: it reaches an `Unlink` step in the first of those two rows, and in the second it
/// answers `ok` with the other writer's mark gone. A removal that answers `Displaced` bare in the second of
/// them fails it too: its line names the mark's name, and the entry that stays stands at the process's. A
/// removal that reads a failed look there as a name that links nothing answers `ok` over the other
/// writer's mark, and one that drops the error of the sync behind a name that links nothing answers `ok`
/// with the sync failed: each fails its row. A removal that tells a failed look behind a lost link under the
/// mark's name fails both rows of such a look by its words. A removal that ends `ok` where a look behind a lost link
/// finds its own file once more fails each of those three rows: it makes one look too few where the name
/// then links nothing, and it answers `ok` over another writer's mark and over its own file. A
/// removal whose look at either name reads no mount fails
/// the rows of the scripted answer, in a run that mounts nothing: it leaves that answer unspent, and it
/// unlinks its file or answers `Displaced`. So does one that unlinks an entry behind a look that found it
/// on another mount, one that leaves it at the process's name, and one whose second look answers by a
/// mount it read ahead of the rename. So do an admission that answers for the mark's name where
/// an entry at a process's
/// name refuses too, which tells the third writer's bytes of no id, and one that reads the mark's name alone,
/// which admits beside the lift's file.
#[test]
fn a_removal_whose_step_fails_or_whose_return_meets_an_entry_replaces_and_drops_nothing() {
    use super::held_directory::{LINKS, MOUNTED, PINNED};
    /// A row of a removal whose file lost its link: whether another writer's mark takes the process's name
    /// behind the pin, whether the comparison answers two mount IDs at the look that follows, the run's
    /// script, the answer and the steps behind that look.
    type Lost<'a> = (
        bool,
        bool,
        &'a [(RecordStep, Scripted)],
        &'a str,
        &'a [RecordStep],
    );
    let set_aside = format!("{MARK}.{}.aside", std::process::id());
    let elsewhere = |name: &str| {
        format!(
            "InvalidData: {MARK}: look: the file {name} stands on another mount (mount ID 7) than its \
             directory (mount ID 3)"
        )
    };
    let aside_current = format!("Aside({set_aside:?}, Current)");
    let pass = (RecordStep::Probe, Scripted::Pass);
    for lift in [true, false] {
        let state = State::new();
        let (_, _, run) = removal(&state, lift);
        let other = Another::new(&state);
        let mut arriving = other.arriving(RecordStep::Rename, 1, state.mark());
        let mark = state.mark();
        let mut third = at_step(RecordStep::Rename, 2, move || {
            fs::write(&mark, "a third writer's").unwrap()
        });
        let hook = move |step| {
            arriving(step);
            third(step);
        };
        let (answer, reached) = scripted_run(&[], hook, run);
        assert_eq!(told(answer), "return: AlreadyExists", "lift: {lift}");
        assert_eq!(steps(&reached), RETURN[..4], "lift: {lift}");
        let stands = [
            (
                MARK.to_owned(),
                inode(&state.mark()),
                Some(b"a third writer's".to_vec()),
            ),
            (
                set_aside.clone(),
                other.inode,
                Some(BOOT.as_bytes().to_vec()),
            ),
        ];
        assert_eq!(state.entries(), stands, "lift: {lift}");
        let next = told(state.lock.admit_boot(Some(BOOT)));
        assert_eq!(next, aside_current, "lift: {lift}");
        assert_eq!(state.entries(), stands, "lift: {lift}");

        let state = State::new();
        let (_, _, run) = removal(&state, lift);
        let other = Another::new(&state);
        let arriving = other.arriving(RecordStep::Rename, 1, state.mark());
        let script = [pass, (RecordStep::Probe, Scripted::Errno(libc::EACCES))];
        let (answer, reached) = scripted_run(&script, arriving, run);
        assert_eq!(told(answer), "look: PermissionDenied", "lift: {lift}");
        assert_eq!(steps(&reached), RETURN, "lift: {lift}");
        assert_eq!(state.entries(), other.alone(), "lift: {lift}");

        let state = State::new();
        let (own, bytes, run) = removal(&state, lift);
        let script = [(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
        let (answer, reached) = scripted_run(&script, |_| {}, run);
        assert_eq!(told(answer), "removal: PermissionDenied", "lift: {lift}");
        assert_eq!(steps(&reached), REMOVAL[..4], "lift: {lift}");
        let stands = [(set_aside.clone(), own, Some(bytes.as_bytes().to_vec()))];
        assert_eq!(state.entries(), stands, "lift: {lift}");
        let next = match lift {
            true => aside_current.as_str(),
            false => "ok",
        };
        assert_eq!(
            told(state.lock.admit_boot(Some(BOOT))),
            next,
            "lift: {lift}"
        );
        assert_eq!(state.entries(), stands, "lift: {lift}");

        let state = State::new();
        let (_, _, run) = removal(&state, lift);
        let script = [(RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC))];
        let (answer, reached) = scripted_run(&script, |_| {}, run);
        assert_eq!(told(answer), "removal: StorageFull", "lift: {lift}");
        assert_eq!(steps(&reached), REMOVAL, "lift: {lift}");
        assert_eq!(state.entries(), [], "lift: {lift}");

        let state = State::new();
        let (own, bytes, run) = removal(&state, lift);
        let script = [(RecordStep::Probe, Scripted::Errno(libc::EACCES))];
        let (answer, reached) = scripted_run(&script, |_| {}, run);
        assert_eq!(told(answer), "look: PermissionDenied", "lift: {lift}");
        assert_eq!(steps(&reached), REMOVAL[..1], "lift: {lift}");
        let stands = [(MARK.to_owned(), own, Some(bytes.as_bytes().to_vec()))];
        assert_eq!(state.entries(), stands, "lift: {lift}");

        let state = State::new();
        let (_, _, run) = removal(&state, lift);
        let other = Another::new(&state);
        let arriving = other.arriving(RecordStep::Rename, 1, state.mark());
        let script = [(RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC))];
        let (answer, reached) = scripted_run(&script, arriving, run);
        assert_eq!(told(answer), "directory sync: StorageFull", "lift: {lift}");
        assert_eq!(steps(&reached), RETURN, "lift: {lift}");
        assert_eq!(state.entries(), other.alone(), "lift: {lift}");

        // Behind the pin of the look at the process's name the removal's file is unlinked there, and the
        // removal looks at that name once more. The rows: the name links nothing; the other writer's mark
        // stands there; the look fails by an errno, with no entry at the name; that mark is found on
        // another mount; and the name links nothing and the directory's sync fails. A name that links
        // nothing is synced behind the look, and no step follows a refusal there.
        let displaced = format!(
            "{set_aside}: its name links another file than the one this process laid or read, which stays \
             as it stands"
        );
        let denied = std::io::Error::from_raw_os_error(libc::EACCES);
        let unlooked = format!("{set_aside}: look: {denied}");
        let refusing = [
            pass,
            pass,
            (RecordStep::Probe, Scripted::Errno(libc::EACCES)),
        ];
        let apart = format!(
            "{set_aside}: look: the file {set_aside} stands on another mount (mount ID 7) than its \
             directory (mount ID 3)"
        );
        let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
        let unsynced = format!("StorageFull: {MARK}: directory sync: {full}");
        let failing = [(RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC))];
        let lost: [Lost; 5] = [
            (false, false, &[], "ok", &REMOVAL[4..]),
            (true, false, &[], &displaced, &[]),
            (false, false, &refusing, &unlooked, &[]),
            (true, true, &[], &apart, &[]),
            (false, false, &failing, &unsynced, &REMOVAL[4..]),
        ];
        for (replaced, mounted, script, said_as, behind) in lost {
            let state = State::new();
            let (_, _, run) = removal(&state, lift);
            let other = replaced.then(|| Another::new(&state));
            let side = other.as_ref().map(|other| other.side.clone());
            let at = aside(&state);
            let mut unlinking = at_step(RecordStep::Rename, 1, move || {
                let (at, side) = (at.clone(), side.clone());
                PINNED.set(Some(Box::new(move || {
                    fs::remove_file(&at).unwrap();
                    if let Some(side) = side {
                        fs::rename(side, &at).unwrap();
                    }
                })));
            });
            let mut third = at_step(RecordStep::Probe, 3, move || {
                if mounted {
                    MOUNTED.set(Some((7, 3)));
                }
            });
            let hook = move |step| {
                unlinking(step);
                third(step);
            };
            let (answer, reached) = scripted_run(script, hook, run);
            let left = (PINNED.take().is_some(), MOUNTED.take().is_some());
            let row = format!(
                "lift: {lift}; replaced: {replaced}; on another mount: {mounted}; {script:?}"
            );
            assert_eq!(
                (said_with_kind(answer).as_str(), left),
                (said_as, (false, false)),
                "{row}"
            );
            let looked = [RecordStep::Probe, RecordStep::Rename, RecordStep::Probe];
            assert_eq!(
                steps(&reached),
                [&looked[..], &looked[2..], behind].concat(),
                "{row}"
            );
            let stands: Vec<_> = (other.iter())
                .map(|other| {
                    (
                        set_aside.clone(),
                        other.inode,
                        Some(BOOT.as_bytes().to_vec()),
                    )
                })
                .collect();
            assert_eq!(state.entries(), stands, "{row}");
            if replaced {
                let next = told(state.lock.admit_boot(Some(BOOT)));
                assert_eq!(next, aside_current, "{row}");
                assert_eq!(state.entries(), stands, "{row}");
            }
        }

        // The first look at the process's name reads a link count of 0 by the look's scripted count while
        // the name still resolves, and the look that follows finds the removal's own file once more with no
        // link left. The rows, by what gives that second answer and what the look behind it finds: the
        // entry is unlinked behind the second look's pin, and the name then links nothing; another writer's
        // mark is renamed over the name behind that pin, and stands there; and every look reads a scripted
        // count of 0, to the thirty-two looks a removal makes behind the first. Each row gives its answer,
        // its steps, what stands, whether a seam was left unspent, and for the mark that stands the boot's
        // next admission.
        let unsettled = format!(
            "{set_aside}: look: the file this process laid or read has no link left, and its name still \
             resolves to it"
        );
        let looks = |count: usize| {
            let mut steps = vec![RecordStep::Probe, RecordStep::Rename];
            steps.extend(vec![RecordStep::Probe; count]);
            steps
        };
        let (mut found, mut required) = (Vec::new(), Vec::new());
        for ends in ["gone", "replaced", "held"] {
            let state = State::new();
            let (own, bytes, run) = removal(&state, lift);
            let other = (ends == "replaced").then(|| Another::new(&state));
            let side = other.as_ref().map(|other| other.side.clone());
            let at = aside(&state);
            let mut probes = 0;
            let hook = move |step| {
                if step != RecordStep::Probe {
                    return;
                }
                probes += 1;
                if probes == 2 || (probes > 2 && ends == "held") {
                    LINKS.set(Some(0));
                }
                if probes == 3 && ends != "held" {
                    let (at, side) = (at.clone(), side.clone());
                    PINNED.set(Some(Box::new(move || match side {
                        Some(side) => fs::rename(side, &at).unwrap(),
                        None => fs::remove_file(&at).unwrap(),
                    })));
                }
            };
            let (answer, reached) = scripted_run(&[], hook, run);
            let left = (LINKS.take().is_some(), PINNED.take().is_some());
            let stands = state.entries();
            let next = (other.as_ref()).map(|_| told(state.lock.admit_boot(Some(BOOT))));
            found.push((
                ends,
                said_with_kind(answer),
                steps(&reached),
                stands,
                left,
                next,
            ));
            let mark = |inode, bytes: &str| {
                vec![(set_aside.clone(), inode, Some(bytes.as_bytes().to_vec()))]
            };
            let spent = (false, false);
            required.push(match &other {
                None if ends == "gone" => {
                    let synced = [looks(3), REMOVAL[4..].to_vec()].concat();
                    (ends, "ok".to_owned(), synced, vec![], spent, None)
                }
                None => (
                    ends,
                    unsettled.clone(),
                    looks(33),
                    mark(own, bytes),
                    spent,
                    None,
                ),
                Some(other) => (
                    ends,
                    displaced.clone(),
                    looks(3),
                    mark(other.inode, BOOT),
                    spent,
                    Some(aside_current.clone()),
                ),
            });
        }
        assert_eq!(found, required, "lift: {lift}");

        // The comparison answers two mount IDs at the look at the mark's name.
        let state = State::new();
        let (own, bytes, run) = removal(&state, lift);
        let first = at_step(RecordStep::Probe, 1, || MOUNTED.set(Some((7, 3))));
        let (answer, reached) = scripted_run(&[], first, run);
        let left = MOUNTED.take().is_some();
        assert_eq!(
            (said_with_kind(answer), left),
            (elsewhere(MARK), false),
            "lift: {lift}"
        );
        assert_eq!(steps(&reached), REMOVAL[..1], "lift: {lift}");
        let stands = [(MARK.to_owned(), own, Some(bytes.as_bytes().to_vec()))];
        assert_eq!(state.entries(), stands, "lift: {lift}");

        // It answers them at the look at the process's name alone, over the removal's own file and over
        // another writer's mark that reached the mark's name behind the first look.
        for arrives in [false, true] {
            let state = State::new();
            let (own, bytes, run) = removal(&state, lift);
            let other = arrives.then(|| Another::new(&state));
            let mut arriving =
                (other.as_ref()).map(|other| other.arriving(RecordStep::Rename, 1, state.mark()));
            let mut second = at_step(RecordStep::Probe, 2, || MOUNTED.set(Some((7, 3))));
            let hook = move |step| {
                if let Some(arriving) = arriving.as_mut() {
                    arriving(step);
                }
                second(step);
            };
            let (answer, reached) = scripted_run(&[], hook, run);
            let left = MOUNTED.take().is_some();
            let row = format!("lift: {lift}; another writer's mark: {arrives}");
            assert_eq!(
                (said_with_kind(answer), left),
                (elsewhere(&set_aside), false),
                "{row}"
            );
            assert_eq!(steps(&reached), RETURN, "{row}");
            let stands = match &other {
                Some(other) => other.alone().to_vec(),
                None => vec![(MARK.to_owned(), own, Some(bytes.as_bytes().to_vec()))],
            };
            assert_eq!(state.entries(), stands, "{row}");
        }
    }
}

/// What a writer that keeps no rule of the tree does with a removal's file once the removal has renamed it
/// to its process's name. Ahead of one step of the removal the writer takes the file from that name: by an
/// unlink for [`Writer::Gone`] and [`Writer::Unsynced`], and by a rename to the side name `kept` for every
/// other row. That step is the removal's look at the name, the run's third step, or its unlink of the
/// name, the fourth ([`beside_at`]). The writer acts once more ahead of the step that follows, whatever
/// step that is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writer {
    /// The file has no link left.
    Gone,
    /// The file has no link left, and the directory's sync is scripted to fail.
    Unsynced,
    /// The file stays at the side name.
    Kept,
    /// The file goes back to the process's name.
    ToAside,
    /// The file goes to the mark's name.
    ToMark,
    /// Another writer's mark of the running boot takes the mark's name.
    Other,
    /// The file goes to the mark's name, where the comparison of the next look answers two mount IDs.
    Apart,
    /// The file goes to the mark's name and is unlinked there behind the pin of the next look.
    Lost,
    /// As [`Writer::Lost`], and the directory's sync is scripted to fail.
    LostUnsynced,
    /// The file goes to the mark's name, and another writer's mark of the running boot is renamed over it
    /// there behind the pin of the next look.
    Replaced,
    /// The file goes to the mark's name, where that look and each look behind it reads a scripted link
    /// count of 0.
    Held,
}

/// What a removal left beside a [`Writer`]: its answer in its printed words, the steps it reached, whether
/// its looks spent the row's scripted answer, the state directory, the inode and the bytes of the removal's
/// file, and the inode of the other writer's mark.
struct Beside {
    said: String,
    steps: Vec<RecordStep>,
    spent: bool,
    state: State,
    own: (u64, Option<Vec<u8>>),
    other: Option<u64>,
}

fn beside(lift: bool, writer: Writer) -> Beside {
    beside_at(3, lift, writer)
}

/// A removal beside `writer`, which takes the file from the process's name ahead of the run's step `first`,
/// counted from 1: the third, the look at that name, or the fourth, the unlink of it.
fn beside_at(first: usize, lift: bool, writer: Writer) -> Beside {
    use super::held_directory::{LINKS, MOUNTED, PINNED};
    let state = State::new();
    let (own, bytes, run) = removal(&state, lift);
    let (mark, at, kept) = (state.mark(), aside(&state), state.dir.join("kept"));
    let other = matches!(writer, Writer::Other | Writer::Replaced).then(|| Another::new(&state));
    let (side, other) = (
        other.as_ref().map(|other| other.side.clone()),
        other.as_ref().map(|other| other.inode),
    );
    let script: &[_] = match writer {
        Writer::Unsynced | Writer::LostUnsynced => {
            &[(RecordStep::DirectorySync, Scripted::Errno(libc::ENOSPC))]
        }
        _ => &[],
    };
    let mut seen = 0_usize;
    let hook = move |_| {
        seen += 1;
        match (seen.checked_sub(first), writer) {
            (Some(0), Writer::Gone | Writer::Unsynced) => fs::remove_file(&at).unwrap(),
            (Some(0), _) => fs::rename(&at, &kept).unwrap(),
            (Some(1), Writer::ToAside) => fs::rename(&kept, &at).unwrap(),
            (Some(1), Writer::Other) => fs::rename(side.as_ref().unwrap(), &mark).unwrap(),
            (
                Some(1),
                Writer::ToMark
                | Writer::Apart
                | Writer::Lost
                | Writer::LostUnsynced
                | Writer::Replaced
                | Writer::Held,
            ) => {
                fs::rename(&kept, &mark).unwrap();
                let (mark, side) = (mark.clone(), side.clone());
                match writer {
                    Writer::Apart => MOUNTED.set(Some((7, 3))),
                    Writer::Lost | Writer::LostUnsynced => {
                        PINNED.set(Some(Box::new(move || fs::remove_file(&mark).unwrap())));
                    }
                    Writer::Replaced => {
                        PINNED.set(Some(Box::new(move || {
                            fs::rename(side.unwrap(), &mark).unwrap()
                        })));
                    }
                    Writer::Held => LINKS.set(Some(0)),
                    _ => {}
                }
            }
            (Some(2..), Writer::Held) => LINKS.set(Some(0)),
            _ => {}
        }
    };
    let (answer, reached) = scripted_run(script, hook, run);
    Beside {
        said: said(answer),
        steps: steps(&reached),
        spent: MOUNTED.take().is_none() & PINNED.take().is_none() & LINKS.take().is_none(),
        state,
        own: (own, Some(bytes.as_bytes().to_vec())),
        other,
    }
}

/// The line of a removal whose step `met` at the process's name found nothing there, with what its look at
/// the mark's name showed.
fn left_by(met: &str, found: &str) -> String {
    let aside = &asides()[0];
    format!(
        "{MARK}: the removal's {met} {aside} behind its rename found nothing there; {MARK}: {found}"
    )
}

/// [`left_by`] for the removal's look at the process's name.
fn left_line(found: &str) -> String {
    left_by("look at", found)
}

const ELSEWHERE: &str = "the look at this name found nothing either, and the file had a link still, so \
                         nothing was unlinked and the mark is not shown removed";
const AGAIN: &str = "the look at this name found the file there again, so nothing was removed";
/// The steps of a removal whose look at the process's name finds nothing there: a look, the rename, the
/// look that finds the name linking nothing, and the look at the mark's name. No return follows, and no
/// unlink.
const LOOKS: [RecordStep; 4] = [
    RecordStep::Probe,
    RecordStep::Rename,
    RecordStep::Probe,
    RecordStep::Probe,
];
/// The steps of a removal whose unlink of the process's name finds nothing there: a look, the rename, the
/// look that finds the removal's file, the unlink, and the look at the mark's name. No return follows.
const UNFOUND: [RecordStep; 5] = [
    RecordStep::Probe,
    RecordStep::Rename,
    RecordStep::Probe,
    RecordStep::Unlink,
    RecordStep::Probe,
];

/// REMOVES-ITS-FILE where the removal's file leaves the process's name behind the rename and stays under a
/// name the removal does not read, for a lift and for an admission's removal of a stale mark: the look at
/// the process's name finds that it links nothing, the removal makes no return and looks at the mark's name,
/// which links nothing either, and it refuses, since its file still has a link: nothing was unlinked, the
/// directory is not synced, and the file stands where the writer keeps it. A removal that makes its return
/// there fails it by the words of a failed rename, and one that counts itself made answers `ok`.
#[test]
fn a_removal_whose_file_left_both_names_and_keeps_a_link_does_not_count_as_made() {
    for lift in [true, false] {
        let seen = beside(lift, Writer::Kept);
        assert_eq!(seen.said, left_line(ELSEWHERE), "lift: {lift}");
        assert_eq!(seen.steps, LOOKS, "lift: {lift}");
        let stands = [("kept".to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
    }
}

/// The same where the writer puts the file back at the process's name ahead of the step that follows the
/// look there: the look at the mark's name finds nothing, the removal refuses in the same words, and the
/// file stands at the process's name, where the boot's next admission judges it: a lift's file refuses the
/// start in that name, and a stale mark's file stays and admits. A removal that makes its return brings the
/// file to the mark's name and refuses in the words of another file over the file it names.
#[test]
fn a_file_put_back_at_the_process_s_name_behind_the_look_stays_there_and_is_judged_there() {
    for lift in [true, false] {
        let seen = beside(lift, Writer::ToAside);
        assert_eq!(seen.said, left_line(ELSEWHERE), "lift: {lift}");
        assert_eq!(seen.steps, LOOKS, "lift: {lift}");
        let stands = [(asides()[0].clone(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
        let next = match lift {
            true => format!("{} {CURRENT}", asides()[0]),
            false => "ok".to_owned(),
        };
        assert_eq!(
            said(seen.state.lock.admit_boot(Some(BOOT))),
            next,
            "lift: {lift}"
        );
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
    }
}

/// The same where the writer puts the file back at the mark's name: the look at the mark's name finds the
/// removal's file there, and the removal refuses in words that say that the look found the file there again
/// and nothing was
/// removed, with the file at the mark's name by its inode and its bytes. The boot's next admission refuses
/// a lift's mark by the running boot's id, and removes a stale one. A removal that makes its return finds
/// nothing to bring back and refuses by the words of a failed rename.
#[test]
fn a_file_put_back_at_the_mark_s_name_behind_the_look_stands_and_nothing_is_removed() {
    for lift in [true, false] {
        let seen = beside(lift, Writer::ToMark);
        assert_eq!(seen.said, left_line(AGAIN), "lift: {lift}");
        assert_eq!(seen.steps, LOOKS, "lift: {lift}");
        let stands = [(MARK.to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
        let next = match lift {
            true => format!("{MARK} {CURRENT}"),
            false => "ok".to_owned(),
        };
        assert_eq!(
            said(seen.state.lock.admit_boot(Some(BOOT))),
            next,
            "lift: {lift}"
        );
    }
}

/// REMOVES-ITS-FILE where the removal's file loses its last link at the process's name ahead of the look
/// there: the look finds a name that links nothing, the look at the mark's name finds nothing either, the
/// file has no link left, and the removal counts as made behind the directory's sync, with no entry left
/// and no return. A removal that makes its return there refuses by the words of a failed rename, and one
/// that ends with no sync, or that takes the file for one that still has a link, fails it too. Where the
/// directory's sync is scripted to fail, the removal answers with the sync's error alone, behind the same
/// steps and with no entry left: one that drops a failed sync answers `ok`, and one that tells the error
/// behind the words of a look that found nothing fails the row by its line.
#[test]
fn a_removal_whose_file_has_no_link_left_at_either_name_is_made_behind_the_sync() {
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let unsynced = format!("{MARK}: directory sync: {full}");
    for (writer, ends) in [(Writer::Gone, "ok"), (Writer::Unsynced, unsynced.as_str())] {
        for lift in [true, false] {
            let row = format!("lift: {lift}; ends: {ends}");
            let seen = beside(lift, writer);
            assert_eq!(seen.said, ends, "{row}");
            let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
            assert_eq!(seen.steps, [&LOOKS[..], &synced[..]].concat(), "{row}");
            assert_eq!(seen.state.entries(), [], "{row}");
        }
    }
}

/// What the look at the mark's name gives behind a file that left the process's name, in its three other
/// answers. Another writer's mark of the running boot stands there: the removal refuses in the words of
/// another file behind the words of the look that found nothing, that mark stands by its inode, its file
/// stays where the writer keeps it, and the mark refuses the boot's next admission. The look fails, by the
/// comparison's scripted answer of two mount IDs over the file put back there: the look's words are the
/// refusal, and the file stands at the mark's name. The file is put back there and unlinked behind that
/// look's pin: the look finds it with no link left, the look that follows finds a name that links nothing,
/// and the removal counts as made behind the directory's sync. Where that sync is scripted to fail, the
/// removal answers with the sync's error alone, behind the same steps and with no entry left: one that
/// drops a failed sync behind those looks answers `ok`. Each row holds that its scripted answer was
/// spent. A removal that takes a failed look, or another file, for a name that links nothing answers `ok`
/// or the words of a file elsewhere, and one that takes its own file with no link left for a mark that
/// stands refuses over a name that links nothing.
///
/// Two rows more hold the looks of the lost link at the mark's name. The file is put back there and another
/// writer's mark of the running boot is renamed over it behind that look's pin: the look finds the
/// removal's file with no link left, the look that follows finds the other mark, and the removal refuses in
/// the words of another file, told in the mark's name, where that mark stands and refuses the boot's next
/// admission. The file is put back there and each look reads a scripted link count of 0: behind the first,
/// the removal looks thirty-two times more and refuses by the words of the bound, with the file at the
/// mark's name. A removal that counts itself made at the first look that finds its file with no link left
/// answers `ok` in both rows, one that tells the refusal in the process's name fails them by its line, and
/// one that looks by another bound fails the second by its steps.
#[test]
fn a_look_at_the_mark_s_name_behind_a_file_that_left_tells_what_it_read() {
    let displaced = "its name links another file than the one this process laid or read, which stays as \
                     it stands";
    let apart = format!(
        "look: the file {MARK} stands on another mount (mount ID 7) than its directory (mount ID 3)"
    );
    let unsettled = "look: the file this process laid or read has no link left, and its name still \
                     resolves to it";
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let unsynced = format!("{MARK}: directory sync: {full}");
    for lift in [true, false] {
        let seen = beside(lift, Writer::Replaced);
        assert_eq!(seen.said, left_line(displaced), "lift: {lift}");
        let steps = [&LOOKS[..], &[RecordStep::Probe]].concat();
        assert_eq!((seen.steps, seen.spent), (steps, true), "lift: {lift}");
        let stands = [(
            MARK.to_owned(),
            seen.other.unwrap(),
            Some(BOOT.as_bytes().to_vec()),
        )];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
        let next = said(seen.state.lock.admit_boot(Some(BOOT)));
        assert_eq!(next, format!("{MARK} {CURRENT}"), "lift: {lift}");

        let seen = beside(lift, Writer::Held);
        assert_eq!(seen.said, left_line(unsettled), "lift: {lift}");
        let steps = [&LOOKS[..], &[RecordStep::Probe; 32]].concat();
        assert_eq!((seen.steps, seen.spent), (steps, true), "lift: {lift}");
        let stands = [(MARK.to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");

        let seen = beside(lift, Writer::Other);
        assert_eq!(seen.said, left_line(displaced), "lift: {lift}");
        assert_eq!(seen.steps, LOOKS, "lift: {lift}");
        let stands = [
            (
                MARK.to_owned(),
                seen.other.unwrap(),
                Some(BOOT.as_bytes().to_vec()),
            ),
            ("kept".to_owned(), seen.own.0, seen.own.1.clone()),
        ];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
        let next = said(seen.state.lock.admit_boot(Some(BOOT)));
        assert_eq!(next, format!("{MARK} {CURRENT}"), "lift: {lift}");

        let seen = beside(lift, Writer::Apart);
        assert_eq!(seen.said, left_line(&apart), "lift: {lift}");
        assert_eq!(
            (seen.steps, seen.spent),
            (LOOKS.to_vec(), true),
            "lift: {lift}"
        );
        let stands = [(MARK.to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");

        for (writer, ends) in [
            (Writer::Lost, "ok"),
            (Writer::LostUnsynced, unsynced.as_str()),
        ] {
            let seen = beside(lift, writer);
            assert_eq!(seen.said, ends, "lift: {lift}");
            let behind = [
                RecordStep::Probe,
                RecordStep::DirectoryOpen,
                RecordStep::DirectorySync,
            ];
            let steps = [&LOOKS[..], &behind[..]].concat();
            assert_eq!((seen.steps, seen.spent), (steps, true), "lift: {lift}");
            assert_eq!(seen.state.entries(), [], "lift: {lift}");
        }
    }
}

/// REMOVES-ITS-FILE where a writer takes the removal's file from the process's name behind the look that
/// found it there and ahead of the unlink, and keeps it under a third name, for a lift and for an
/// admission's removal of a stale mark: the unlink finds nothing, the removal looks at the mark's name,
/// which links nothing, and it refuses, since its file has a link still: nothing was unlinked, the
/// directory is not synced, and the file stands where the writer keeps it. A removal that counts an unlink
/// that found nothing as made answers `ok` behind a directory sync.
#[test]
fn an_unlink_that_finds_nothing_while_the_file_keeps_a_link_does_not_count_as_made() {
    for lift in [true, false] {
        let seen = beside_at(4, lift, Writer::Kept);
        assert_eq!(seen.said, left_by("unlink of", ELSEWHERE), "lift: {lift}");
        assert_eq!(seen.steps, UNFOUND, "lift: {lift}");
        let stands = [("kept".to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
    }
}

/// The same where the writer then puts the file at the mark's name: the removal's look there finds its
/// file again and it refuses in words that say so, with nothing unlinked, no directory sync and the file
/// at the mark's name by its inode and its bytes. The boot's next admission refuses a lift's mark by the
/// running boot's id, and removes a stale one. A removal that counts an unlink that found nothing as made
/// answers `ok` while its mark stands.
#[test]
fn an_unlink_that_finds_nothing_with_the_file_at_the_mark_s_name_again_removes_nothing() {
    for lift in [true, false] {
        let seen = beside_at(4, lift, Writer::ToMark);
        assert_eq!(seen.said, left_by("unlink of", AGAIN), "lift: {lift}");
        assert_eq!(seen.steps, UNFOUND, "lift: {lift}");
        let stands = [(MARK.to_owned(), seen.own.0, seen.own.1.clone())];
        assert_eq!(seen.state.entries(), stands, "lift: {lift}");
        let next = match lift {
            true => format!("{MARK} {CURRENT}"),
            false => "ok".to_owned(),
        };
        assert_eq!(
            said(seen.state.lock.admit_boot(Some(BOOT))),
            next,
            "lift: {lift}"
        );
    }
}

/// The same where the writer unlinks the file at the process's name ahead of the removal's unlink: the
/// unlink finds nothing, the look at the mark's name finds nothing either, the file has no link left, and
/// the removal counts as made behind the directory's sync, with no entry left. A removal that syncs behind
/// an unlink that found nothing, with no look at the mark's name, fails it by its steps, and one that
/// takes the file for one that still has a link refuses.
#[test]
fn an_unlink_that_finds_nothing_with_no_link_left_is_made_behind_the_sync() {
    for lift in [true, false] {
        let seen = beside_at(4, lift, Writer::Gone);
        assert_eq!(seen.said, "ok", "lift: {lift}");
        let synced = [RecordStep::DirectoryOpen, RecordStep::DirectorySync];
        assert_eq!(
            seen.steps,
            [&UNFOUND[..], &synced[..]].concat(),
            "lift: {lift}"
        );
        assert_eq!(seen.state.entries(), [], "lift: {lift}");
    }
}

/// REMOVES-ITS-FILE where a link stands at a name: a removal reads each name as the entry itself and follows
/// no link. A link at the mark's name to the very file a lift holds, which stands under another name, is
/// another entry than that file: the lift refuses as `Displaced` at its first look, and the link and the file
/// stand. The same link put at the name behind a removal's look, for a lift and for a stale admission, is
/// taken aside, read there as another entry than the removal's file, and renamed back: the link stands at the
/// mark's name and the file under its other name. A look that follows a link takes the link for the removal's
/// file and unlinks it.
#[test]
fn a_link_to_a_removal_s_own_file_is_another_entry_than_the_file() {
    let state = State::new();
    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    fs::rename(state.mark(), state.dir.join("kept")).unwrap();
    symlink("kept", state.mark()).unwrap();
    assert_eq!(
        fs::read(state.mark()).unwrap(),
        BOOT.as_bytes(),
        "premise: the link resolves to the laid file"
    );
    let before = state.entries();
    let (answer, reached) = scripted_run(&[], |_| {}, || state.lock.lift_boot_mark(laid));
    assert_eq!(told(answer), "Displaced");
    assert_eq!(steps(&reached), [RecordStep::Probe]);
    assert_eq!(state.entries(), before);

    for lift in [true, false] {
        let state = State::new();
        let (own, bytes, run) = removal(&state, lift);
        let (mark, kept) = (state.mark(), state.dir.join("kept"));
        let linking = at_step(RecordStep::Rename, 1, move || {
            fs::rename(&mark, &kept).unwrap();
            symlink("kept", &mark).unwrap();
        });
        let (answer, reached) = scripted_run(&[], linking, run);
        assert_eq!(told(answer), "Displaced", "lift: {lift}");
        assert_eq!(steps(&reached), RETURN, "lift: {lift}");
        let entries = state.entries();
        let named: Vec<_> = (entries.iter())
            .map(|(name, _, bytes)| (name.as_str(), bytes.as_deref()))
            .collect();
        assert_eq!(
            named,
            [(MARK, None), ("kept", Some(bytes.as_bytes()))],
            "lift: {lift}: the link at the mark's name and the file under its other name"
        );
        assert_eq!(entries[1].1, own, "lift: {lift}: the removal's own file");
        assert_eq!(
            fs::read_link(state.mark()).unwrap(),
            Path::new("kept"),
            "lift: {lift}"
        );
    }
}

/// The name the other writer of the case of a removal under a mount moves the removal's file to: no name of
/// the form a removal sets the mark aside to, so no admission lists it.
const MOVED: &str = "moved";

/// The code a copy exits with where it cannot leave its mount namespace for a copy of it and unmount there
/// the copy of its bind.
const NO_NAMESPACE: i32 = 54;

/// The four state directories of the case of a removal under a mount, each with whether its removal is a
/// lift of a laid mark, where the other is an admission's removal of a stale mark; the step of the removal
/// at whose first occurrence the other writer acts; and whether the removing thread then leaves the mount
/// namespace that holds the writer's bind.
const REMOVALS: [(&str, bool, RecordStep, bool); 4] = [
    ("lift", true, RecordStep::Probe, true),
    ("admission", false, RecordStep::Probe, true),
    ("behind", true, RecordStep::Rename, true),
    ("within", true, RecordStep::Probe, false),
];

/// Moves the calling thread out of its mount namespace into a copy of it and unmounts there the copy of the
/// mount at `over`, so that no mount of the thread's namespace covers `over` while the mount of the
/// namespace it left stands. Returns a descriptor of the namespace it left: a mount namespace that no task
/// and no descriptor holds is torn down, and its mounts with it. The copy is of the same user namespace, so
/// its mounts are not locked, and the bind is private, so its unmount reaches no other namespace. The move
/// belongs in the forked copy of a one-case child, as the copy's first namespaces do.
fn apart_from(over: &Path) -> Result<fs::File, i32> {
    crate::exact_child::child_only();
    let left = fs::File::open("/proc/self/ns/mnt").map_err(|_| NO_NAMESPACE)?;
    let over = CString::new(over.as_os_str().as_bytes()).map_err(|_| NO_NAMESPACE)?;
    // SAFETY: `unshare` takes its flags by value, and `over` is NUL-terminated and outlives the call of
    // `umount2`.
    let moved = unsafe {
        libc::unshare(libc::CLONE_NEWNS) == 0 && libc::umount2(over.as_ptr(), libc::MNT_DETACH) == 0
    };
    moved.then_some(left).ok_or(NO_NAMESPACE)
}

/// Plays the other writer of the case of a removal under a mount in the state directory `dir`, at one step
/// of a removal: it moves the removal's file to [`MOVED`], writes a mark of the running boot of its own at
/// the mark's name and binds the removal's file over that name, in the calling thread's mount namespace,
/// which is the one `held`, a duplicate of the owner lock's descriptor, was opened in. Under `apart` the
/// thread then leaves that namespace ([`apart_from`]). Returns six rows and the descriptor that keeps the
/// left namespace: three premises, read in the namespace the removal then runs in; the words of an entry on
/// another mount for the name the removal's refusing look reads, the process's name `aside` under `carried`
/// and the mark's name otherwise, with the two mount IDs the kernel states in the namespace of the bind; the
/// directory's entries as the writer left them ahead of the bind; and `aside`. The third premise renames the
/// entry to the process's name through `held` as a removal does, looks there by device and inode and
/// renames it back, or states the kernel's refusal of that rename.
fn covered(
    dir: &Path,
    held: &HeldDirectory,
    aside: &str,
    carried: bool,
    apart: bool,
) -> Result<(Vec<String>, Option<fs::File>), i32> {
    let (mark, moved) = (dir.join(MARK), dir.join(MOVED));
    fs::rename(&mark, &moved)
        .and_then(|()| fs::write(&mark, BOOT))
        .map_err(|_| NO_PLACE)?;
    let entries = entries_of(dir);
    // The copy's probe made a bind ahead of this one, so a refusal here is no host that mounts nothing.
    mount_code(&moved, &mark, c"", libc::MS_BIND).map_err(|_| NOT_COVERED)?;
    let (file, directory) = (mount_id(&mark)?, mount_id(dir)?);
    if file == directory {
        return Err(NOT_COVERED);
    }
    let left = match apart {
        true => Some(apart_from(&mark)?),
        false => None,
    };
    let covers = mount_id(&mark)? != mount_id(dir)?;
    let own = fs::File::open(&moved).map_err(|_| NO_PLACE)?;
    let (name, to) = (OsStr::new(MARK), OsStr::new(aside));
    let first = held.links(name, &own).map_err(|_| NO_PLACE)?;
    let renamed = match held.rename_noreplace(name, to) {
        Ok(()) => {
            let second = held.links(to, &own).map_err(|_| NO_PLACE)?;
            held.rename_noreplace(to, name).map_err(|_| NO_PLACE)?;
            format!(
                "is made, a look by device and inode passes there: {second}, and the entry goes back"
            )
        }
        Err(error) => format!("is refused: {:?}", error.kind()),
    };
    let at = if carried { aside } else { MARK };
    let rows = vec![
        format!("premise: a mount of the removal's namespace covers {MARK}: {covers}"),
        format!(
            "premise: through the lock's descriptor a look by device and inode at {MARK} passes: {first}"
        ),
        format!("premise: the rename of {MARK} to the process's name {renamed}"),
        format!(
            "the file {at} stands on another mount (mount ID {file}) than its directory (mount ID \
             {directory})"
        ),
        format!("{entries:?}"),
        aside.to_owned(),
    ];
    Ok((rows, left))
}

/// Runs in a copy, in a user namespace and a mount namespace of its own, behind the copy's probe
/// ([`probed`]). For each state directory of
/// [`REMOVALS`] it takes the directory's owner lock, so that the lock's descriptor is opened in the namespace
/// that then holds the bind, and runs the directory's removal with the other writer ([`covered`]) at the
/// directory's step. Returns eight rows for each directory: the six of [`covered`], the removal's answer
/// with the kind of its error, and the steps the removal reached.
fn removed_under_mounts(root: &Path) -> Result<Vec<String>, i32> {
    own_user_namespace(libc::CLONE_NEWNS)?;
    probed(root)?;
    let aside = format!("{MARK}.{}.aside", std::process::id());
    let mut rows = Vec::new();
    for (state, lift, at, apart) in REMOVALS {
        let dir = root.join(state);
        let lock = OwnerLock::acquire(&dir).map_err(|_| NO_LOCK)?;
        let held = lock.directory().try_clone().map_err(|_| NO_LOCK)?;
        let owner = &lock;
        let run: Run<'_> = if lift {
            let laid = owner.lay_boot_mark(BOOT).map_err(|_| NO_PLACE)?;
            Box::new(move || owner.lift_boot_mark(laid))
        } else {
            fs::write(dir.join(MARK), EARLIER).map_err(|_| NO_PLACE)?;
            Box::new(move || owner.admit_boot(Some(BOOT)))
        };
        let shown = Rc::new(RefCell::new(Err(NOT_COVERED)));
        let (shows, to) = (Rc::clone(&shown), aside.clone());
        let writing = at_step(at, 1, move || {
            *shows.borrow_mut() = covered(&dir, &held, &to, at == RecordStep::Rename, apart);
        });
        let (answer, reached) = scripted_run(&[], writing, run);
        let (premises, _left) = shown.replace(Err(NOT_COVERED))?;
        rows.extend(premises);
        rows.extend([said_with_kind(answer), format!("{:?}", steps(&reached))]);
    }
    Ok(rows)
}

/// REMOVES-ITS-FILE under a mount, over real mounts, for a removing thread in another mount namespace than
/// the state directory's descriptor and for one in the same. In each of four state directories the owner
/// lock is taken in the mount namespace that then holds a bind, and at one step of a removal another writer
/// moves the removal's file to another name, puts its own mark of the running boot at the mark's name and
/// binds the removal's file over that name. In three directories the removing thread then stands in a copy
/// of that namespace in which no mount covers the name: a lift and an admission's removal of a stale mark
/// with the writer at the first look, and a lift with the writer at the rename, behind the first look. In
/// the fourth, a lift with the writer at the first look, the thread stays. The premises show the fault's
/// ground in each: read by its path in the removing thread's namespace, the mark's name is covered by no
/// mount in the three and by one in the fourth; through the lock's descriptor a look by device and inode at
/// the mark's name passes, since a lookup through a descriptor crosses a mount of the descriptor's
/// namespace; and from the other namespace the kernel makes the rename of that name to the process's name,
/// a look by device and inode passes there too, and the entry is renamed back, where in the fourth
/// directory the kernel refuses that rename of a mount point of the thread's own namespace.
///
/// Each removal refuses at a look, by an error of invalid data that names the entry as one on another mount
/// than its directory, with the two mount IDs the kernel states in the namespace of the bind: at the first
/// look, with no rename, where the writer acted ahead of it, and at the look at the process's name where
/// the writer acted behind the first look and the removal's rename carried the entry under the mount there.
/// That removal makes no unlink and renames the entry back to the mark's name, by the steps of a return.
/// Read outside every namespace of the copy, where no mount covers them, the other writer's mark stands at
/// the mark's name by its inode and its bytes in each directory, and the removal's file stands at the name
/// the writer moved it
/// to. The case mounts in a user namespace and a mount namespace of a copy's own: where its host refuses
/// the user namespace, the wait for the copy fails with that refusal. Where the host refuses the copy's
/// first bind, of a scratch file over itself and ahead of every lock, lay and removal, the case is not run,
/// and a later bind that is refused fails it.
///
/// A removal that looks by device and inode fails the first three directories: both looks pass through
/// the mount, the kernel refuses neither the rename nor the unlink to a thread of another mount namespace,
/// and the other writer's mark is unlinked and reported removed; in the fourth it answers with the kernel's
/// refusal of its rename. A removal that holds its first look alone to the directory's mount fails the
/// third directory, where it unlinks the mark at the process's name, and so does one that leaves the
/// entry at the process's name behind a look that found it on another mount, by the steps and by the name
/// the mark stands at.
#[test]
fn a_removal_unlinks_no_entry_under_a_mount_from_another_mount_namespace() {
    run_body(
        "bind::boot_mark_tests::a_removal_unlinks_no_entry_under_a_mount_from_another_mount_namespace",
        DEADLINE,
        || {
            let owner = fs::metadata("/proc/self").unwrap().uid();
            // The guard removes the tree where the case returns or unwinds, as where the wait for the copy
            // panics. It stays in this process: the copy ends through `_exit` and drops nothing.
            let scratch = ReplayScratch::create(&states(owner), "boot-mark-removal-mount");
            let root = scratch.path();
            for (state, ..) in REMOVALS {
                let dir = root.join(state);
                fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
                drop(OwnerLock::acquire(&dir).unwrap());
            }
            let until = Instant::now() + (DEADLINE - STOP);
            let code = in_a_copy_by(until, || reported(root, removed_under_mounts));
            let report = fs::read_to_string(root.join("report"));
            let after = REMOVALS.map(|(state, ..)| entries_of(&root.join(state)));
            fs::remove_dir_all(root).unwrap();
            match code {
                0 => {}
                NO_MOUNT => {
                    return not_run("this host refuses a mount in a user and mount namespace");
                }
                MOUNT_FAILED => panic!("premise: a mount fails with an error other than a refusal"),
                NO_LOCK => panic!("premise: the copy takes the owner lock of each state directory"),
                NO_PLACE => panic!("premise: the copy lays, moves and reads each entry"),
                NOT_COVERED => panic!("premise: a file is bound over the mark's name"),
                NO_NAMESPACE => panic!(
                    "premise: the copy leaves its mount namespace for a copy of it and unmounts the bind's \
                     copy there"
                ),
                NO_REPORT => panic!("premise: the copy writes its report"),
                code => panic!("the copy exited {code}"),
            }
            let report = report.expect("the copy's report");
            let rows: Vec<&str> = report.lines().collect();
            let row = |at: usize, of: usize| rows.get(8 * at + of).copied().unwrap_or_default();
            let (mut seen, mut expected) = (rows.clone(), Vec::new());
            let (mut outside, mut standing) = (Vec::new(), Vec::new());
            for (at, (state, lift, step, apart)) in REMOVALS.into_iter().enumerate() {
                let (mounts, left, aside) = (row(at, 3), row(at, 4), row(at, 5));
                let carried = step == RecordStep::Rename;
                let renamed = match apart {
                    true => {
                        "is made, a look by device and inode passes there: true, and the entry goes back"
                    }
                    false => "is refused: ResourceBusy",
                };
                let reached = match carried {
                    true => &RETURN[..],
                    false => &REMOVAL[..1],
                };
                expected.extend([
                    format!("premise: a mount of the removal's namespace covers {MARK}: {}", !apart),
                    format!(
                        "premise: through the lock's descriptor a look by device and inode at {MARK} \
                         passes: true"
                    ),
                    format!("premise: the rename of {MARK} to the process's name {renamed}"),
                    mounts.to_owned(),
                    left.to_owned(),
                    aside.to_owned(),
                    format!("InvalidData: {MARK}: look: {mounts}"),
                    format!("{reached:?}"),
                ]);
                // Read outside every namespace of the copy: the names and the bytes, whether each entry is
                // the file the other writer left, by its inode, and the entry the refusing look names.
                let looked = if carried { aside } else { MARK };
                let named = mounts
                    .strip_prefix("the file ")
                    .and_then(|rest| rest.split(' ').next());
                let held: Vec<_> = (after[at].iter())
                    .map(|(name, _, bytes)| {
                        (name.as_str(), bytes.as_deref().map(String::from_utf8_lossy))
                    })
                    .collect();
                outside.push(format!(
                    "{state}: the look names {named:?}; the entries are {held:?}; each is the file the \
                     other writer left: {}",
                    format!("{:?}", after[at]) == left
                ));
                let own = if lift { BOOT } else { EARLIER };
                standing.push(format!(
                    "{state}: the look names {:?}; the entries are {:?}; each is the file the other \
                     writer left: true",
                    Some(looked),
                    [(MARK, Some(BOOT)), (MOVED, Some(own))]
                ));
            }
            let outside: Vec<&str> = outside.iter().map(String::as_str).collect();
            seen.extend(outside);
            expected.extend(standing);
            assert_eq!(
                seen, expected,
                "each removal is refused at a look, the other writer's mark is not unlinked, and it stands \
                 at the mark's name behind each refusal"
            );
        },
    );
}

/// Each of the three acts goes through the lock's held descriptor of the state directory, and none by the
/// directory's path. The locked directory is renamed aside, and a stand-in takes its path with a mark of the
/// running boot of its own. Under the lock an admission finds no mark and admits. Its listing is the locked
/// directory's too: an entry of the running boot at a process's aside name there refuses the start in that
/// name, and the same entry in the stand-in alone refuses none. A lay links its mark in the
/// locked directory and reports a directory sync that is scripted to fail for that directory's device and
/// inode alone; the lift removes the laid mark; and an admission removes a stale mark of the locked directory.
/// The stand-in keeps its one entry through all of it. An act by the lock's saved path meets the stand-in's
/// mark and fails it: its admission is refused as `Current`. An admission that lists by that path, or that
/// opens a listed name by it, reads no aside entry of the locked directory and fails it as well.
#[test]
fn each_act_goes_through_the_held_directory_and_none_by_its_path() {
    /// Puts the locked directory back at its path, in the stand-in's place, so that the state's own drop
    /// removes it.
    struct Back(PathBuf, PathBuf);
    impl Drop for Back {
        fn drop(&mut self) {
            let removed = fs::remove_dir_all(&self.0).and_then(|()| fs::rename(&self.1, &self.0));
            if !std::thread::panicking() {
                removed.unwrap();
            }
        }
    }
    let state = State::new();
    let held = state.dir.with_extension("held");
    fs::rename(&state.dir, &held).unwrap();
    let _back = Back(state.dir.clone(), held.clone());
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&state.dir)
        .unwrap();
    fs::write(state.mark(), BOOT).unwrap();
    let stand_in = state.entries();
    let locked = fs::metadata(&held).unwrap();

    assert_eq!(
        told(state.lock.admit_boot(Some(BOOT))),
        "ok",
        "no mark stands in the locked directory"
    );
    let [_, other] = asides();
    fs::write(held.join(&other), BOOT).unwrap();
    let before = (entries_of(&held), state.entries());
    assert_eq!(
        said(state.lock.admit_boot(Some(BOOT))),
        format!("{other} {CURRENT}"),
        "an aside entry of the locked directory"
    );
    assert_eq!((entries_of(&held), state.entries()), before);
    fs::rename(held.join(&other), state.dir.join(&other)).unwrap();
    assert_eq!(
        told(state.lock.admit_boot(Some(BOOT))),
        "ok",
        "an aside entry of the stand-in alone"
    );
    fs::remove_file(state.dir.join(&other)).unwrap();
    let on_locked = Scripted::ErrnoOn {
        errno: libc::ENOSPC,
        device: locked.dev(),
        inode: locked.ino(),
    };
    let script = [(RecordStep::DirectorySync, on_locked)];
    let (laid, reached) = scripted_run(&script, |_| {}, || state.lock.lay_boot_mark(BOOT));
    assert_eq!(told(laid), "directory sync: StorageFull");
    assert_eq!(
        reached[5],
        (RecordStep::DirectorySync, Some(on_locked)),
        "the sync that failed is the locked directory's"
    );
    assert_eq!(entries_of(&held), []);

    let laid = state.lock.lay_boot_mark(BOOT).unwrap();
    let named: Vec<_> = (entries_of(&held).into_iter())
        .map(|(name, _, bytes)| (name, bytes))
        .collect();
    assert_eq!(named, [(MARK.to_owned(), Some(BOOT.as_bytes().to_vec()))]);
    assert_eq!(told(state.lock.lift_boot_mark(laid)), "ok");
    assert_eq!(entries_of(&held), []);

    fs::write(held.join(MARK), EARLIER).unwrap();
    assert_eq!(told(state.lock.admit_boot(Some(BOOT))), "ok");
    assert_eq!(entries_of(&held), []);
    assert_eq!(state.entries(), stand_in, "the stand-in's mark stands");
}
