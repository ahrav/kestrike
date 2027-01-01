//! The capture tenure over the cell's simulated rig.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::super::cell::binding::{self, OwnerLock, Records};
use super::super::cell::commands::{own_euid, within};
use super::super::cell::ops::{
    Class, Op, Ops, Outcome, Request, STAGED_LIMIT, TRIES, budget, key_bytes,
};
use super::super::cell::owner::{CellRig, Cut, Opened, Refused, Shape};
use super::super::cell::phases::Plan;
use super::super::cell::samples::{FILE_LIMIT, Samples};
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tape::Tape;
use super::super::cell::timed::{Bounds, Ends, Mode, Row, Sample, run};
use super::cell_form;
pub(in crate::storage::device::spdk::hardware_tests) use super::measure_tests::{
    acquired_once_free, lifecycle_once_free,
};
use super::pass::{Flight, GAP_S, pace_us};
use super::tenure::{
    Arm, Captured, Counted, CutSpan, OWNED, SHARE_PERCENT, Spanned, Stand, Stretch, UNFRESH,
    UNHELD, admitted_pinned_by, captured, held_form, held_form_with, held_path, identity, looped,
    thread_cpu_us,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::register::INTERPOSE_BEFORE_CUTOFF;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{BufferArena, CaptureError, ReadEvent, ServingAuthority, Storage};

pub(super) const TAPE: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
pub(super) const FIRST_US: u64 = 5_000_000;
pub(super) const STEP_US: u64 = 250;

/// A state directory of the calling case alone, in a root of the case's own. The root is a directory that this value makes under a base that `cell_form::scratch_checked` takes: only root and the cases' own user can rename an entry on the way to such a base. The fixture holds the root by a descriptor that names it and reads nothing of it, opened with no following of a link: that open takes none of the root's permission bits, so the fixture rests on no bit that the caller's umask leaves or takes. It takes the root only where its owner, read through that descriptor, is the user the check trusts: mode 0700 admits whoever owns the root, and the owner of an entry can rename it in a sticky parent, so a root that a file system hands to another account is that account's to enter and to move. Under a base the check takes, a root that the trusted user owns keeps its name and never moves. The state directory is the root's one child at first, made through the root's descriptor: a case that renames the state directory away vacates a name inside that root, which no other user can take. Both directories are set to mode 0700 behind their making, each through a descriptor on it and neither by its name, ahead of every open that reads or enters them, whatever a base that hands its group down adds to the mode and whatever the caller's umask takes from it. The drop removes what stands in the root, through the root's descriptor, and then the root at its name where that name still holds the directory behind the descriptor.
pub(in super::super) struct Dir {
    root: PathBuf,
    dir: PathBuf,
    /// The descriptor that names the root, opened as a directory with no following of a link; it reads nothing of the root.
    held: std::fs::File,
}

impl Dir {
    pub(in super::super) fn new() -> Self {
        let base = cell_form::scratch_base();
        Self::rooted(&base).unwrap_or_else(|entry| {
            let (base, entry) = (base.display(), entry.display());
            panic!("the cases' base {base} is refused at {entry}")
        })
    }

    /// A state directory in a root made under `base` and trusted to the calling thread's effective user, the user that `cell_form::scratch_checked` trusts on the way to `base`: [`rooted_for`](Self::rooted_for) with that user.
    pub(in super::super) fn rooted(base: &Path) -> Result<Self, PathBuf> {
        Self::rooted_for(base, own_euid())
    }

    /// A state directory in a root made under `base`, or the path that `cell_form::scratch_checked` refuses `base` with, with nothing made under it, or the path of a root that is not `owner`'s or that holds an entry when the fixture takes it. `owner` is the user the root is trusted to, taken as `scratch::checked` takes its user, so a case hands another user than its own.
    ///
    /// The root is made by one exclusive `mkdir` and taken by [`taken`](Self::taken): named by a descriptor that follows no link and reads nothing of it ([`directory`](Self::directory)), and its owner and its mode are read through that descriptor and by no name. The mode is set through the descriptor ahead of every open that reads the root or enters it, so the fixture does not rest on what the caller's umask left of the mode the `mkdir` asked for. A root that cannot be named so, whose owner is not `owner`, or that does not read mode 0700 behind the fixture's setting of it through the descriptor is refused with the root's path and removed. Of these, a root that was named is removed where its name still holds the directory behind the descriptor, which is empty and the fixture's own making, and every other entry stays as it stands. A root that could not be named is removed at its name, which takes an empty directory there and leaves any other entry.
    ///
    /// Nothing ties the directory behind the descriptor to the one the `mkdir` made: the fixture names the root a second time, and an account that a file system handed the new entry to can move another directory to that name in between. The root the fixture made holds no entry. So the fixture reads the root's entries once, through the descriptor's path and by no name, at the first point at which the root can be read, behind the mode's setting, and ahead of the state directory's making. A root that holds an entry at that read, or whose entries cannot be read, is refused with the root's path. To such a root the fixture has done one thing: it set the mode to 0700 through the descriptor. It makes no state directory in it, writes nothing in it, removes no entry of it and leaves the directory at its name. A root whose state directory cannot be made is removed again by the drop.
    fn rooted_for(base: &Path, owner: u32) -> Result<Self, PathBuf> {
        let base = cell_form::scratch_checked(base)?;
        Self::taken(crate::scratch::own_dir(&base, "io2", 0o700), owner)
    }

    /// The taking of the directory at the name `root` as a root trusted to `owner`, as the doc of [`rooted_for`](Self::rooted_for) states it, or `root` where the directory is refused. `rooted_for` hands it the root it made. A case hands it a directory that the case put at a name, as another's move can put one at the root's name behind the `mkdir`.
    fn taken(root: PathBuf, owner: u32) -> Result<Self, PathBuf> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        // Whether the directory behind `held` is `owner`'s and reads mode 0700 once it is set through `held`, by that descriptor's path: a descriptor that reads nothing of its directory sets no mode itself.
        let private = |held: &std::fs::File| -> std::io::Result<bool> {
            if held.metadata()?.uid() != owner {
                return Ok(false);
            }
            std::fs::set_permissions(within(held), std::fs::Permissions::from_mode(0o700))?;
            Ok(held.metadata()?.mode() & 0o7777 == 0o700)
        };
        let Ok(held) = Self::directory(&root) else {
            // Nothing tells a root that could not be named from another entry at its name: an empty directory there is removed, and any other entry stays.
            let _ = std::fs::remove_dir(&root);
            return Err(root);
        };
        if !private(&held).unwrap_or(false) {
            let _ = Self::unmade(&root, &held);
            return Err(root);
        }
        // A root the fixture made holds no entry here. A root that holds one, or whose entries cannot be read, is not taken as the fixture's making: it is refused as it stands, and nothing of it is removed.
        let vacant = std::fs::read_dir(within(&held)).map(|mut entries| entries.next().is_none());
        if !vacant.unwrap_or(false) {
            return Err(root);
        }
        let dir = root.join("state");
        let own = Self { root, dir, held };
        let inside = within(&own.held).join("state");
        let made = std::fs::DirBuilder::new().mode(0o700).create(&inside);
        made.expect("the state directory in the case's root");
        let state = Self::directory(&inside).expect("the state directory, opened in its root");
        let kept = private(&state).expect("the state directory's owner and mode");
        assert!(
            kept,
            "the state directory is the root's owner's, of mode 0700"
        );
        Ok(own)
    }

    /// Names the directory at `path` by a descriptor that reads nothing of it (`O_PATH`), following no link at its last name. The open takes none of the directory's permission bits, so it stands whatever mode the directory has; what stands in the directory is reached through the descriptor's path, behind the fixture's setting of the mode.
    fn directory(path: &Path) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).custom_flags(flags).open(path)
    }

    /// Removes the empty directory at the name `root` where that name still holds the directory behind `held`, by their device and inode numbers. An entry that took the name is another's making and stays, with an error.
    fn unmade(root: &Path, held: &std::fs::File) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let (named, own) = (std::fs::symlink_metadata(root)?, held.metadata()?);
        if (named.dev(), named.ino()) != (own.dev(), own.ino()) {
            let another = "the root's name holds another entry, which stays";
            return Err(std::io::Error::other(another));
        }
        std::fs::remove_dir(root)
    }

    /// Removes what the fixture made and what the case left in it: each entry of the root, through the root's descriptor, and then the root itself by [`unmade`](Self::unmade).
    fn removed(&self) -> std::io::Result<()> {
        for entry in std::fs::read_dir(within(&self.held))? {
            let entry = entry?;
            match entry.file_type()?.is_dir() {
                true => std::fs::remove_dir_all(entry.path())?,
                false => std::fs::remove_file(entry.path())?,
            }
        }
        Self::unmade(&self.root, &self.held)
    }

    pub(in super::super) fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let removed = self.removed();
        if !std::thread::panicking() {
            removed.unwrap();
        }
    }
}

/// The plan of the golden tape: eight objects of the large class, three gets a second, two seconds of the steady phase, one of the saturation and three of the restart's span, and 60 at most of the refill.
pub(super) fn plan() -> Plan {
    let shape = Shape {
        bytes: 64 * 1024 * 1024,
        keys: 8 + 9,
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 256,
                body: 1024 * 1024,
            },
        ],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    let bounds = (u64::MAX, FILE_LIMIT);
    cell_form::plan(shape, "made-run-1", (8, 3), [2, 1, 3, 60], bounds)
}

/// The simulated rig is its own stand: both stretches run over it, and it makes each session at the open that takes it.
impl<'a> Stand<'a> for Sim<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        arm.stretch(self, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Ok(())
    }
}

/// A simulated rig that runs `hook` on the open volume's storage once, in its first step at or behind `at_us` on the case's clock that is no earlier than the step a case holds it back to ([`HOOK_FROM`]), and that closes the open volume in its first step at or behind `close_us`. It is its own stand.
pub(super) struct Hooked<'a, 'h> {
    pub(super) sim: Sim<'a>,
    pub(super) now: &'h Cell<u64>,
    pub(super) at_us: u64,
    pub(super) hook: Option<fn(&Storage<TestPlatform>)>,
    pub(super) close_us: Option<u64>,
}

impl<'a> Rig<'a> for Hooked<'a, '_> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        STEPS.set(STEPS.get() + 1);
        self.sim.step(volume, out);
        if self.now.get() >= self.at_us
            && STEPS.get() >= HOOK_FROM.get()
            && let Some(hook) = self.hook.take()
        {
            hook(volume.storage());
        }
        if self.close_us.is_some_and(|at| self.now.get() >= at) {
            self.close_us = None;
            let _ = volume.close();
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a> CellRig<'a> for Hooked<'a, '_> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.sim.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> Planner {
        self.sim.planner()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.sim.authority()
    }

    fn records(&mut self) -> Option<&mut Records> {
        self.sim.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.sim.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn device_dir(&self) -> Result<cell_form::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

impl<'a> Stand<'a> for Hooked<'a, '_> {
    fn lock(&self) -> Option<&OwnerLock> {
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        arm.stretch(self, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Ok(())
    }
}

/// Runs the capture tenure of `plan` over `stand` in `dir`, on a clock that gains [`STEP_US`] at each reading behind `now`.
pub(super) fn clocked<'a, S: Stand<'a>>(
    stand: &mut S,
    plan: &Plan,
    dir: &Path,
    now: &Cell<u64>,
) -> Captured {
    let tape = Tape::parse(TAPE).unwrap();
    captured(stand, dir, plan, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    })
}

/// Runs the capture tenure of `plan` over a simulated rig that `set` prepared, and returns what it left with the rig's count of stopped drivers.
fn simulated(plan: &Plan, dir: &Dir, set: impl FnOnce(&mut Sim<'_>)) -> (Captured, u32) {
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    set(&mut sim);
    let ran = clocked(&mut sim, plan, dir.path(), &Cell::new(FIRST_US));
    (ran, sim.stops)
}

/// Runs the capture tenure of `plan` over a simulated rig as it is built.
pub(super) fn played(plan: &Plan, dir: &Dir) -> (Captured, u32) {
    simulated(plan, dir, |_| {})
}

/// Runs the capture tenure of `plan` over a simulated rig that runs `hook` on the open volume's storage once, in its first step at or behind `at_us`.
pub(super) fn hooked(
    plan: &Plan,
    dir: &Dir,
    at_us: u64,
    hook: fn(&Storage<TestPlatform>),
) -> (Captured, u32) {
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us,
        hook: Some(hook),
        close_us: None,
    };
    let ran = clocked(&mut rig, plan, dir.path(), &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    (ran, rig.sim.stops)
}

/// Runs the capture tenure of `plan` over a simulated rig that closes the open volume in its first step at or behind `close_us`.
fn closed(plan: &Plan, dir: &Dir, close_us: u64) -> (Captured, u32) {
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: u64::MAX,
        hook: None,
        close_us: Some(close_us),
    };
    let ran = clocked(&mut rig, plan, dir.path(), &now);
    assert!(rig.close_us.is_none(), "premise: the rig closed the volume");
    (ran, rig.sim.stops)
}

/// One phase of a samples text: its word, its opening and closing readings, and each row's intended time, start, end, operation, key, outcome and bytes.
struct Phase {
    word: String,
    begin_us: u64,
    command_us: Option<u64>,
    end_us: u64,
    rows: Vec<(u64, u64, u64, String, u64, String, u64)>,
}

fn phases(text: &str) -> Vec<Phase> {
    let mut phases: Vec<Phase> = Vec::new();
    for line in text.lines().skip(1) {
        let value: Value = serde_json::from_str(line).unwrap();
        let word = |value: &Value| value.as_str().unwrap().to_owned();
        if let Some(row) = value.as_array() {
            let number = |at: usize| row[at].as_u64().unwrap();
            let row = (
                number(0),
                number(1),
                number(2),
                word(&row[3]),
                number(4),
                word(&row[6]),
                number(5),
            );
            phases.last_mut().unwrap().rows.push(row);
        } else if let Some(begin_us) = value["begin_us"].as_u64() {
            phases.push(Phase {
                word: word(&value["phase"]),
                begin_us,
                command_us: value["command_us"].as_u64(),
                end_us: 0,
                rows: Vec::new(),
            });
        } else {
            let open = phases.last_mut().unwrap();
            assert_eq!(value["phase"], open.word.as_str(), "{line}");
            open.end_us = value["end_us"].as_u64().unwrap();
        }
    }
    phases
}

/// The capture tenure opens cold behind its zeroing, and its samples file holds the tape's header, `load`, `restart` and `refill` with no row, and the two capture spans: the steady rows whose key lies below the population, each at its intended time, and the saturation rows in a closed cycle, every one a get that hit. One pass stood in flight through both spans at the pace of its units, and ran intact to its end behind the saturation.
#[test]
fn the_capture_tenure_plays_the_tape_s_hits_under_one_paced_pass_and_sends_no_fill() {
    let (plan, dir) = (plan(), Dir::new());
    let ahead_us = thread_clock_us();
    let (ran, stops) = played(&plan, &dir);
    let around_us = (ahead_us.zip(thread_clock_us())).map(|(ahead, behind)| behind - ahead);
    assert_eq!(
        (&ran.cut, stops),
        (&None, 2),
        "the zeroing's driver and the tenure's"
    );
    let open = ran.open.as_ref().unwrap();
    assert_eq!(
        (open.open, open.owner_file, &open.cut),
        (Opened::Cold, false, &None)
    );
    assert!(ran.samples.whole() && ran.stands());
    let text = ran.samples.text();
    let tape = Tape::parse(TAPE).unwrap();
    let header: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    let golden = tape.header();
    let stated = serde_json::json!({
        "form": 1, "kind": golden.kind, "seed": golden.seed,
        "workload_sha256": golden.workload_sha256, "run": plan.run,
    });
    assert_eq!(header, stated);
    let (fill, miss) = ("\"fill\"", "\"miss\"");
    assert!(!text.contains(fill) && !text.contains(miss), "{text}");

    let phases = phases(text);
    let words: Vec<&str> = phases.iter().map(|phase| phase.word.as_str()).collect();
    assert_eq!(words, ["load", "steady", "saturation", "restart", "refill"]);
    let [load, steady, saturation, restart, refill] = phases.as_slice() else {
        panic!("{text}");
    };
    for empty in [load, restart, refill] {
        assert!(empty.rows.is_empty(), "{}: {text}", empty.word);
    }
    for uncommanded in [load, steady, saturation] {
        let word = &uncommanded.word;
        assert_eq!(uncommanded.command_us, None, "{word}: {text}");
    }
    assert!(load.begin_us < load.end_us && load.end_us <= steady.begin_us);
    assert!(steady.end_us <= saturation.begin_us);
    let behind = Some(restart.begin_us);
    assert!(saturation.end_us <= restart.begin_us && restart.command_us == behind);
    let ends = (
        restart.end_us,
        refill.begin_us,
        refill.command_us,
        refill.end_us,
    );
    assert_eq!(
        ends,
        (restart.begin_us, restart.begin_us, behind, restart.begin_us)
    );

    let steady_rows = (plan.rate * plan.steady_s) as usize;
    let hits = (tape.open()[..steady_rows].iter()).filter(|row| row.request.key < plan.population);
    let intended: Vec<(u64, u64)> = hits
        .map(|row| (steady.begin_us + row.offset_us.unwrap(), row.request.key))
        .collect();
    assert_eq!(
        intended.len(),
        4,
        "premise: two of the six steady rows read a new key"
    );
    let played = |phase: &Phase| -> Vec<(u64, u64)> {
        (phase.rows.iter().map(|row| (row.0, row.4))).collect()
    };
    assert_eq!(played(steady), intended);
    let cycle = tape.saturation().iter().map(|row| row.request.key).cycle();
    let cycled: Vec<u64> = cycle.take(saturation.rows.len()).collect();
    let keys: Vec<u64> = saturation.rows.iter().map(|row| row.4).collect();
    assert_eq!(keys, cycled);
    assert!(
        saturation.rows.len() > tape.saturation().len(),
        "the cycle wraps"
    );
    for row in steady.rows.iter().chain(&saturation.rows) {
        assert_eq!((row.3.as_str(), row.5.as_str()), ("get", "hit"), "{row:?}");
        assert!(row.6 > 0, "a hit of some bytes: {row:?}");
    }
    for span in [steady, saturation] {
        let ordered = |row: &(u64, u64, u64, String, u64, String, u64)| {
            span.begin_us <= row.0 && row.0 <= row.1 && row.1 <= row.2 && row.2 <= span.end_us
        };
        assert!(span.rows.iter().all(ordered), "{}: {text}", span.word);
    }
    assert!(
        saturation.rows.iter().all(|row| row.0 == row.1),
        "a closed cycle"
    );
    let second = 1_000_000;
    assert!(saturation.end_us - saturation.begin_us >= plan.saturation_s * second);
    let cutoff = saturation.begin_us + plan.saturation_s * second;
    assert!(
        saturation.rows.iter().all(|row| row.1 < cutoff),
        "no row of the cycle starts at its cutoff or behind it"
    );
    let latest = saturation.rows.iter().map(|row| row.2).max().unwrap();
    assert_eq!(saturation.end_us, cutoff.max(latest));

    let spanned = |phase: &'static str, span: &Phase, cpu_us: Option<u64>, ahead_us: u64| {
        let length_us = span.end_us - span.begin_us;
        let sampled = span.rows.len() as u64;
        Spanned {
            phase,
            length_us,
            flight: Flight {
                in_flight_us: length_us - ahead_us,
                released_us: 0,
            },
            rows: Counted {
                completed: sampled,
                hits: sampled,
                refused: 0,
                failed: 0,
                ..Counted::default()
            },
            cpu_us,
        }
    };
    let [first, second_span] = ran.spans.as_slice() else {
        panic!("{:?}", ran.spans);
    };
    let readable = around_us.is_some();
    assert_eq!(
        (first.cpu_us.is_some(), second_span.cpu_us.is_some()),
        (readable, readable),
        "a span states a processor time where this thread's processor clock can be read, and none where it cannot"
    );
    // Both spans run on the calling thread between the two `thread_clock_us` readings, so `around_us` bounds their combined `cpu_us`.
    let spent_us = (first.cpu_us.zip(second_span.cpu_us)).map(|(first, second)| first + second);
    assert!(
        spent_us <= around_us,
        "the two spans state {spent_us:?} of the {around_us:?} the thread's clock gained around the tenure"
    );
    // The steady span counts from the clock's first reading behind the pass's start, one step of the made clock behind its opening reading, and credits that step to no word; the saturation opens behind the start and is in flight for its whole length.
    let both = vec![
        spanned("steady", steady, first.cpu_us, STEP_US),
        spanned("saturation", saturation, second_span.cpu_us, 0),
    ];
    assert_eq!(ran.spans, both);
    assert_eq!(
        ran.encode_us,
        Some(STEP_US),
        "the poll that encoded the cut, from its reading to the loop's first reading behind it"
    );
    let outlast = (plan.steady_s + GAP_S + plan.saturation_s) * second;
    assert!(ran.units > 0 && ran.intact);
    assert_eq!(ran.pace_us, pace_us(outlast, ran.units));
    let spans = saturation.end_us - steady.begin_us;
    assert!(
        u64::from(ran.units - 1) * ran.pace_us > spans,
        "the last unit waits behind both spans"
    );
    assert!(
        restart.begin_us - steady.begin_us < u64::from(ran.units - 1) * ran.pace_us,
        "behind the saturation the pass ends ahead of its last unit's paced time"
    );
}

/// The calling thread's processor time in microseconds, read from `CLOCK_THREAD_CPUTIME_ID` by a call of its own and not through [`thread_cpu_us`]: `None` where `clock_gettime` fails or states a negative field.
fn thread_clock_us() -> Option<u64> {
    let mut spent = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes one `timespec` through the pointer, which names a live local of that type, and keeps no pointer.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut spent) };
    let seconds = u64::try_from(spent.tv_sec).ok()?;
    let nanos = u64::try_from(spent.tv_nsec).ok()?;
    (read == 0).then_some(seconds * 1_000_000 + nanos / 1_000)
}

/// The inner and outer `thread_clock_us` intervals bound the CPU time measured by [`thread_cpu_us`] because both functions sample the same thread clock. Scheduling delays can extend the sleep, but the clock advances only while the thread runs.
#[test]
fn the_thread_s_processor_time_gains_what_its_clock_gains_and_a_sleep_adds_none() {
    const BURNED_US: u64 = 20_000;
    const SLEPT_US: u64 = 50_000;
    let direct = || thread_clock_us().expect("premise: this host reads a thread's processor clock");
    let reader = || thread_cpu_us().expect("the reader states a time where the clock can be read");

    let (outer_from, from, inner_from) = (direct(), reader(), direct());
    let mut inner_to = inner_from;
    while inner_to - inner_from < BURNED_US {
        inner_to = direct();
    }
    let (to, outer_to) = (reader(), direct());
    let (inner, outer) = (inner_to - inner_from, outer_to - outer_from);
    let gained = to.checked_sub(from);
    assert!(
        gained.is_some_and(|gained| inner <= gained && gained <= outer),
        "over the spent stretch the reader gained {gained:?}, the clock {inner} inside and {outer} outside"
    );

    let (outer_from, from) = (direct(), reader());
    std::thread::sleep(std::time::Duration::from_micros(SLEPT_US));
    let (to, outer_to) = (reader(), direct());
    let outer = outer_to - outer_from;
    let gained = to.checked_sub(from);
    assert!(
        gained.is_some_and(|gained| gained <= outer && gained * 10 < SLEPT_US),
        "over a sleep of {SLEPT_US} the reader gained {gained:?}, the clock {outer} outside"
    );
}

/// The capture arm stands only over a tenure with no cut, an intact pass, a whole samples file and two spans that each held: one of these alone, changed in a tenure that stands, stands the arm down.
#[test]
fn the_capture_arm_stands_only_over_an_uncut_intact_whole_tenure_whose_two_spans_held() {
    let (plan, dir) = (plan(), Dir::new());
    let mut ran = played(&plan, &dir).0;
    assert!(ran.stands());
    for at in 0..2 {
        let whole = ran.spans[at].flight;
        let share = (ran.spans[at].length_us * SHARE_PERCENT).div_ceil(100);
        assert!(share > 0, "premise: a span of some length");
        ran.spans[at].flight.in_flight_us = share - 1;
        assert!(!ran.stands(), "span {at}: a microsecond under the share");
        ran.spans[at].flight.in_flight_us = share;
        assert!(ran.stands(), "span {at}: at the share");
        ran.spans[at].flight.released_us = 1;
        assert!(!ran.stands(), "span {at}: a microsecond released");
        ran.spans[at].flight = whole;
        assert!(ran.stands());
    }
    ran.intact = false;
    assert!(!ran.stands(), "a pass that is not intact");
    ran.intact = true;
    let saturation = ran.spans.pop().unwrap();
    assert!(!ran.stands(), "one span");
    ran.spans.push(saturation);
    ran.cut = Some(Cut::new("made"));
    assert!(!ran.stands(), "a cut");
    ran.cut = None;
    assert!(ran.stands());
    let mut open = Samples::bounded(FILE_LIMIT);
    open.begin("load", FIRST_US, None).unwrap();
    ran.samples = open;
    assert!(!ran.stands(), "a samples file with a phase open");
}

/// A get of a key that left the cache inside the capture `steady` misses: the span is cut there with the rows it took written, no fill and no miss row follows them, and the tenure is stopped.
#[test]
fn a_get_that_misses_cuts_its_capture_span_ahead_of_the_fill_and_stops_the_tenure() {
    let invalidate: fn(&Storage<TestPlatform>) = |storage| {
        let gone = storage.invalidate(&key_bytes(4), TRIES, &mut budget());
        assert!(gone.is_ok(), "premise: key 4 left the cache");
    };
    let (plan, dir) = (plan(), Dir::new());
    let (ran, stops) = hooked(&plan, &dir, FIRST_US + 600_000, invalidate);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    let missed = "steady: the get of key 4 missed, and a capture span sends no fill";
    assert_eq!((cut, stops), (Some(missed), 2));
    assert!(!ran.stands() && !ran.intact && !ran.samples.whole());
    assert!(ran.spans.is_empty());
    let text = ran.samples.text();
    let phases = phases(text);
    let steady = phases.last().unwrap();
    assert_eq!(steady.word, "steady", "{text}");
    let taken: Vec<(u64, &str, &str)> = (steady.rows.iter())
        .map(|row| (row.4, row.3.as_str(), row.5.as_str()))
        .collect();
    assert_eq!(
        taken.first(),
        Some(&(4, "get", "hit")),
        "the hit of key 4 ahead of its miss: {text}"
    );
    assert!(
        taken.iter().all(|row| (row.1, row.2) == ("get", "hit")),
        "no fill and no miss row: {text}"
    );
}

/// A tape whose rows the plan's classes or its own load do not carry starts no tenure. A load row of a class the plan lacks, a steady get below the population of another class than its key was loaded with, a saturation get of such a class, and a tape and a plan of no population are each cut with `tape` ahead of the zeroing. A steady get of another class at a key the tenure does not play fits, and the tenure runs uncut. Spans whose sum passes the clock are cut with `a span past the clock`, ahead of the zeroing too.
#[test]
fn a_tape_of_other_classes_and_spans_past_the_clock_cut_the_capture_tenure_ahead_of_its_zeroing() {
    let run = |plan: &Plan, text: &str| {
        let (tape, dir) = (Tape::parse(text).unwrap(), Dir::new());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let mut now = FIRST_US;
        let ran = captured(&mut sim, dir.path(), plan, &tape, || {
            now += STEP_US;
            Some(now)
        });
        (ran, sim.stops)
    };
    let unstarted = |what: &str, (ran, stops): (Captured, u32), cut: &str| {
        let found = ran.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!((found, stops), (Some(cut), 0), "{what}");
        assert!(
            ran.open.is_none() && ran.spans.is_empty() && !ran.stands(),
            "{what}"
        );
    };
    let unfit = [
        (
            "a load row of a class the plan lacks",
            "[null,\"fill\",3,1,1]",
            "[null,\"fill\",3,2,1]",
        ),
        (
            "a steady get of another class than its key's",
            "[0,\"get\",4,1,1]",
            "[0,\"get\",4,0,1]",
        ),
        (
            "a saturation get of another class than its key's",
            "[null,\"get\",2,1,1]",
            "[null,\"get\",2,0,1]",
        ),
    ];
    for (what, row, other) in unfit {
        assert_eq!(TAPE.matches(row).count(), 1, "premise: {what}");
        unstarted(what, run(&plan(), &TAPE.replace(row, other)), "tape");
    }
    let (header, rest) = TAPE.split_once('\n').unwrap();
    let open = &rest[rest.find("{\"section\":\"open\"").unwrap()..];
    let open = &open[..open.find("{\"section\":\"saturation\"").unwrap()];
    let empty = format!(
        "{header}\n{{\"section\":\"load\",\"rows\":0}}\n{open}{{\"section\":\"saturation\",\"rows\":0}}\n"
    );
    let unpopulated = Plan {
        population: 0,
        ..plan()
    };
    unstarted("no population", run(&unpopulated, &empty), "tape");

    let unplayed = ("[333333,\"get\",8,1,1]", "[333333,\"get\",8,0,1]");
    assert_eq!(TAPE.matches(unplayed.0).count(), 1, "premise");
    let (ran, stops) = run(&plan(), &TAPE.replace(unplayed.0, unplayed.1));
    assert_eq!(
        (ran.cut, stops),
        (None, 2),
        "a key the tenure does not play"
    );

    let long = Plan {
        saturation_s: u64::MAX / 1_000_000,
        ..plan()
    };
    unstarted("spans", run(&long, TAPE), "a span past the clock");
}

/// A plan and a tape of two workloads start no tenure: a plan of another rate than the tape's, of another population than the tape's load, or with more steady rows than the tape's open section holds is cut with `tape` ahead of the zeroing.
#[test]
fn a_plan_the_tape_does_not_fit_cuts_the_capture_tenure_ahead_of_its_zeroing() {
    let unfit = [
        Plan { rate: 2, ..plan() },
        Plan {
            population: 10,
            ..plan()
        },
        Plan {
            population: 7,
            ..plan()
        },
        Plan {
            steady_s: 4,
            ..plan()
        },
    ];
    for plan in unfit {
        let (ran, stops) = played(&plan, &Dir::new());
        let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
        let pair = (plan.rate, plan.population, plan.steady_s);
        assert_eq!((cut, stops), (Some("tape"), 0), "{pair:?}");
        assert!(ran.open.is_none() && ran.spans.is_empty() && !ran.stands());
    }
}

/// A pair the five phases refuse ahead of their zeroing starts no capture tenure, though the tenure would play none of the rows at fault: an open section of another length than the plan's rate over the longer of its steady and its restart span, a get at a new key of a class the plan lacks, and new keys out of their order are each cut with `tape` ahead of the zeroing.
#[test]
fn a_pair_the_five_phases_refuse_cuts_the_capture_tenure_ahead_of_its_zeroing() {
    let unstarted = |what: &str, plan: &Plan, text: &str| {
        let (tape, dir) = (Tape::parse(text).unwrap(), Dir::new());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let mut now = FIRST_US;
        let ran = captured(&mut sim, dir.path(), plan, &tape, || {
            now += STEP_US;
            Some(now)
        });
        let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!((cut, sim.stops), (Some("tape"), 0), "{what}");
        assert!(ran.open.is_none() && ran.spans.is_empty(), "{what}");
    };
    let short = Plan {
        restart_span_s: 2,
        ..plan()
    };
    unstarted(
        "an open section a second longer than the plan's",
        &short,
        TAPE,
    );
    let unfit = [
        (
            "a get at a new key of a class the plan lacks",
            "[333333,\"get\",8,1,1]",
            "[333333,\"get\",8,2,1]",
        ),
        (
            "a second new key that is not the next one",
            "[1666666,\"get\",9,1,1]",
            "[1666666,\"get\",10,1,1]",
        ),
    ];
    for (what, row, other) in unfit {
        assert_eq!(TAPE.matches(row).count(), 1, "premise: {what}");
        unstarted(what, &plan(), &TAPE.replace(row, other));
    }
}

/// A plan that could not load, or whose spans do not fit the clock, starts no capture tenure, by the five phases' checks ahead of their zeroing and their words: a class of no body, though no row of the tape is of it, concurrent fills that pass the staging limit by one byte, and a refill cap, a restart span or a saturation of more seconds than the clock holds in microseconds, are each cut ahead of the stand's admission and the zeroing. The stand here holds the owner lock of another directory than the one the tenure is asked to run in, so its admission refuses the plan that fits: under each plan at fault the cut is the plan's, the stand is asked for no stretch and no draw, and the directory keeps its owner file and every other entry as it stood.
#[test]
fn a_plan_that_could_not_load_cuts_the_capture_tenure_ahead_of_its_admission_and_its_zeroing() {
    let mut bodiless = plan();
    bodiless.shape.classes.push(Class {
        metadata: 64,
        body: 0,
    });
    let mut overstaged = plan();
    overstaged.shape.classes[1] = Class {
        metadata: 1,
        body: STAGED_LIMIT / 2,
    };
    let past = STAGED_LIMIT / 2 + 1;
    // A span of this many seconds does not fit the clock in microseconds.
    let unclocked = u64::MAX / 1_000_000 + 1;
    let uncapped = Plan {
        refill_cap_s: unclocked,
        ..plan()
    };
    let unrestarted = Plan {
        restart_span_s: unclocked,
        ..plan()
    };
    let unsaturated = Plan {
        saturation_s: unclocked,
        ..plan()
    };
    let rows = [
        (bodiless, "class 2: a body of 0 bytes".to_owned()),
        (
            overstaged,
            format!("staged: 2 fills of {past} bytes pass {STAGED_LIMIT}"),
        ),
        (uncapped, "refill_cap_s: a span past the clock".to_owned()),
        (
            unrestarted,
            "restart_span_s: a span past the clock".to_owned(),
        ),
        (
            unsaturated,
            "saturation_s: a span past the clock".to_owned(),
        ),
        (
            plan(),
            "state-directory: the owner lock holds another".to_owned(),
        ),
    ];
    for (asked, cut) in rows {
        let (shaped, dir, elsewhere) = (plan(), Dir::new(), Dir::new());
        furnished(dir.path(), "this cell");
        let before = entries(dir.path());
        let lock = OwnerLock::acquire(elsewhere.path()).unwrap();
        let arena = shaped.shape.arena(TestPlatform::heap(4096));
        let mut stand = Locked {
            sim: Sim::shaped(&arena, &shaped.shape),
            lock: &lock,
            named: dir.path(),
            behind: None,
            calls: Vec::new(),
        };
        let ran = clocked(&mut stand, &asked, dir.path(), &Cell::new(FIRST_US));
        assert_eq!(ran.cut.map(|cut| cut.what), Some(cut.clone()));
        assert!(stand.calls.is_empty() && stand.sim.stops == 0, "{cut}");
        assert!(ran.open.is_none() && ran.spans.is_empty(), "{cut}");
        assert!(entries(dir.path()) == before, "{cut}: an entry changed");
    }
}

/// A capture tenure that cut itself as unfresh over the simulated rig in `dir`, with the count of the rig's stopped drivers: its stand plants an owner file behind the zeroing, the open reads it, and the file is gone at the open's admission, so the open comes back live behind an owner file it read and the tenure stops it ahead of its load.
pub(super) fn unfresh(plan: &Plan, dir: &Dir) -> (Captured, u32) {
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Planting {
        sim: Sim::shaped(&arena, &plan.shape),
        dir: dir.path().to_owned(),
    };
    let owner = dir.path().join(state::OWNER);
    let (mut now, mut found) = (FIRST_US, 0);
    let ran = captured(&mut stand, dir.path(), plan, &tape, || {
        // The first reading that finds the planted file opens the serving stretch, ahead of the open's read of the file; the second is the open's admission, behind that read.
        found += u32::from(owner.exists());
        if found == 2 {
            std::fs::remove_file(&owner).unwrap();
        }
        now += STEP_US;
        Some(now)
    });
    (ran, stand.sim.stops)
}

/// An owner file that the open read and that is gone at the open's admission passes that admission, and the open comes back live behind the file it read. The capture tenure takes a cold open that read no owner file and no other: it stops that tenure ahead of its load, is cut by the words of an open that is not fresh, and keeps the open's record.
#[test]
fn an_open_that_read_an_owner_file_cuts_the_capture_tenure_though_the_file_is_gone_at_its_admission()
 {
    let (ran, stops) = unfresh(&plan(), &Dir::new());
    assert_eq!(ran.cut, Some(Cut::new(UNFRESH)));
    let open = ran.open.as_ref().unwrap();
    assert!(
        open.owner_file && open.open != Opened::Refused && open.session.is_some(),
        "{open:?}"
    );
    assert_eq!(stops, 2, "the zeroing's driver and the stopped tenure's");
    assert!(phases(ran.samples.text()).is_empty(), "no load");
    assert!(!ran.stands() && ran.spans.is_empty());
}

/// A run whose limit cuts the capture `steady` at the first reading behind the poll that encoded the pass's cut states that poll's time, since both of its readings were taken. The least limit under which the tenure encodes its cut, found by halving, is the reading behind the encoding poll: the tenure is cut with `limit` there, and the encode's time is the one step of the clock between the two readings.
#[test]
fn a_tenure_cut_at_the_reading_behind_the_encoding_poll_states_the_encode_s_time() {
    let limited = |steps: u64| {
        let plan = Plan {
            limit_us: FIRST_US + steps * STEP_US,
            ..plan()
        };
        played(&plan, &Dir::new()).0
    };
    let (mut under, mut at) = (0, 1 << 12);
    assert!(
        limited(under).units == 0 && limited(at).units > 0,
        "premise: the halving's ends"
    );
    while at - under > 1 {
        let mid = under + (at - under) / 2;
        match limited(mid).units {
            0 => under = mid,
            _ => at = mid,
        }
    }
    let ran = limited(at);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, ran.spans.len()), (Some("limit"), 0));
    assert_eq!((ran.units > 0, ran.encode_us), (true, Some(STEP_US)));
}

thread_local! {
    /// What the storage's capture slot read in the one step a case's hook ran in: `Ok` under a pass in flight and the slot's refusal otherwise. `None` where the hook ran in no step.
    static SLOT: Cell<Option<Result<(), CaptureError>>> = const { Cell::new(None) };
    /// The count of the steps that the hooked rigs of the calling case have taken.
    static STEPS: Cell<u64> = const { Cell::new(0) };
    /// The count of [`STEPS`] that a hooked rig's hook is held back to, whatever the case's clock reads: 0 where a case sets none.
    static HOOK_FROM: Cell<u64> = const { Cell::new(0) };
}

/// A cut at the clock's reading behind the storage's start of the pass leaves no pass in flight for the tenure's stop. The clock gives no reading there, so the pass's start returns the cut with the pass started, and the tenure ends that pass ahead of the cut's handing on: the rig's first step behind the cut, which stands ahead of the stop and its teardown of the driver, reads the storage's capture slot idle. The clock is asked for no reading behind the cut. The tenure is cut with `clock` and stopped, and leaves no span and no unit. The samples hold the steady span as opened at that cut, so the tenure leaves its phase in `cut_span` with a count of zero rows.
#[test]
fn a_cut_at_the_clock_s_reading_behind_the_pass_s_start_ends_the_pass_ahead_of_the_stop() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let opened_us = phases(played(&plan, &Dir::new()).0.samples.text())[1].begin_us;
    let read: fn(&Storage<TestPlatform>) = |storage| {
        let capture = cell_form::membership(storage).unwrap();
        SLOT.set(Some(capture.submission_allowed()));
    };
    let (dir, now, cut_at) = (Dir::new(), Cell::new(FIRST_US), Cell::new(0));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: opened_us + STEP_US,
        hook: Some(read),
        close_us: None,
    };
    // The reading directly behind the one the steady span opens with is the one behind the pass's start: the clock gives none there and none behind it, and counts how often it is asked.
    let ran = captured(&mut rig, dir.path(), &plan, &tape, || {
        if now.get() >= opened_us {
            cut_at.set(cut_at.get() + 1);
            now.set(opened_us + STEP_US);
            return None;
        }
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, cut_at.get()), (Some("clock"), 1), "one cut reading");
    assert_eq!(
        SLOT.get(),
        Some(Err(CaptureError::Idle)),
        "the capture slot at the rig's first step behind the cut"
    );
    assert_eq!((ran.spans.len(), ran.units, ran.intact), (0, 0, false));
    assert_eq!(rig.sim.stops, 2, "the tenure is stopped");
    let steady = &phases(ran.samples.text())[1];
    assert_eq!(
        (steady.word.as_str(), steady.begin_us),
        ("steady", opened_us)
    );
    let no_row = Some(CutSpan {
        phase: "steady",
        rows: Counted::default(),
        drained_hits: 0,
    });
    assert_eq!(
        ran.cut_span, no_row,
        "the span that opened and did not close"
    );
}

/// A pass whose end finds the capture mutex busy is left after one step behind the cut, and the cut is handed on. The rig holds the capture mutex for good from a step inside the capture `steady`, behind the pass's start, so the pass stays at the turn it stood at. The clock then gives no reading, which cuts the span: the tenure cuts its pass off, which puts the pass at its end's turn, and steps the owner's loop. That step's try at the pass's end finds the mutex busy, as every later step's would, so the tenure takes one step of the rig behind the cut and no second, where the rig's patience allows 2^20 of them. The tenure is cut with `clock` and stopped, and its pass is not intact. The same tenure with the mutex free ends its pass at that one step: the capture slot reads idle in the rig's first step behind the cut. A cut that finds a unit's command outstanding, with the mutex free, takes two steps behind it: the first takes the command's result, which puts the pass at its end's turn, and only the second ends the pass, so the slot reads idle in the rig's second step. A loop that left the pass wherever a step put it at its end's turn, or behind its first step whatever that step did, would take one step there and leave the pass started. For that row the clock gives no third reading behind the capture `saturation`'s close: the pass's unpaced end staged its first unit's write at its first step, and the poll of its second step completed that write, so the cut finds the pass waiting on a result the volume holds.
#[test]
fn a_pass_whose_end_finds_the_capture_busy_is_left_after_one_step_behind_the_cut() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let plain = phases(played(&plan, &Dir::new()).0.samples.text());
    let (opened_us, closed_us) = (plain[1].begin_us, plain[2].end_us);
    let hold: fn(&Storage<TestPlatform>) = |storage| {
        std::mem::forget(cell_form::membership(storage).unwrap());
    };
    let read: fn(&Storage<TestPlatform>) = |storage| {
        let capture = cell_form::membership(storage).unwrap();
        SLOT.set(Some(capture.submission_allowed()));
    };
    // The hold runs in a step a few readings behind the pass's start, and the clock gives no reading a few readings behind that step.
    let (held_us, cut_us) = (opened_us + 4 * STEP_US, opened_us + 12 * STEP_US);
    // Two readings behind the saturation's close the pass waits on its first unit's write.
    let waits_us = closed_us + 2 * STEP_US;
    let idle = Some(Err(CaptureError::Idle));
    let rows = [
        (hold, held_us, cut_us, 1, None, "held"),
        (read, cut_us + STEP_US, cut_us, 1, idle, "free"),
        (read, waits_us + STEP_US, waits_us, 2, idle, "outstanding"),
    ];
    for (hook, at_us, cut_us, steps, slot, word) in rows {
        let (dir, now, at_cut) = (Dir::new(), Cell::new(FIRST_US), Cell::new(None));
        SLOT.set(None);
        HOOK_FROM.set(0);
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut rig = Hooked {
            sim: Sim::shaped(&arena, &plan.shape),
            now: &now,
            at_us,
            hook: Some(hook),
            close_us: None,
        };
        // At its cut the clock moves one step on, which a slot's read waits for, and holds that read back to the row's last step behind the cut.
        let ran = captured(&mut rig, dir.path(), &plan, &tape, || {
            if now.get() >= cut_us {
                if at_cut.get().is_none() {
                    at_cut.set(Some(STEPS.get()));
                    HOOK_FROM.set(STEPS.get() + steps);
                    now.set(cut_us + STEP_US);
                }
                return None;
            }
            now.set(now.get() + STEP_US);
            Some(now.get())
        });
        let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!(cut, Some("clock"), "the cut is handed on: {word}");
        let at_cut = at_cut.get().expect("premise: the clock cut the span");
        let behind = STEPS.get() - at_cut;
        assert_eq!(behind, steps, "the steps behind the cut: {word}");
        assert!(rig.hook.is_none(), "premise: the hook ran: {word}");
        assert_eq!(SLOT.get(), slot, "the slot at the last step: {word}");
        assert_eq!((ran.intact, rig.sim.stops), (false, 2), "{word}");
    }
}

/// An open that the rig refuses cuts the tenure with the open's refusal and keeps the open's record. A stop that fails behind a cut span is named behind that cut, and a stop that fails behind spans that ran whole is the tenure's cut, over an intact pass and a whole samples file.
#[test]
fn a_refused_open_and_a_failed_stop_are_named_in_the_tenure_s_cut() {
    let (plan, dir) = (plan(), Dir::new());
    let (ran, stops) = simulated(&plan, &dir, |sim| sim.store_refuses = true);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, stops), (Some("open refused store"), 1));
    let open = ran.open.as_ref().unwrap();
    assert_eq!(open.reason_code, "store");
    assert!(!ran.stands() && ran.spans.is_empty());

    let limited = Plan {
        limit_us: FIRST_US + 600_000,
        ..self::plan()
    };
    let (ran, stops) = simulated(&limited, &dir, |sim| sim.stop_refused_at = Some(2));
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, stops), (Some("limit; stop stop-driver"), 2));

    let (ran, stops) = simulated(&plan, &dir, |sim| sim.stop_refused_at = Some(2));
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, stops), (Some("stop-driver"), 2));
    assert!(ran.intact && ran.samples.whole() && ran.spans.len() == 2);
    assert!(!ran.stands(), "a tenure whose stop failed");
}

/// A pass that stays at one turn behind the capture `saturation` cuts the tenure there with its turn, and the tenure is stopped. The cut falls at the first reading a gap's length or more behind that span's recorded close: a run whose limit lies at that length reads its limit there, and a run whose limit lies one reading behind it reads the pass's cut.
#[test]
fn a_pass_that_stays_behind_the_saturation_cuts_the_tenure_a_gap_behind_its_close() {
    let hold: fn(&Storage<TestPlatform>) = |storage| {
        std::mem::forget(cell_form::membership(storage).unwrap());
    };
    let stayed = "capture-end: the pass stood at Unit(Write(0)) 30 s behind the capture saturation";
    let held = |limit_us: u64| {
        let plan = Plan { limit_us, ..plan() };
        let (ran, stops) = hooked(&plan, &Dir::new(), FIRST_US + 600_000, hold);
        assert!(!ran.stands() && !ran.intact && stops == 2);
        ran
    };
    let ran = held(u64::MAX);
    assert_eq!(ran.cut.as_ref().map(|cut| cut.what.as_str()), Some(stayed));
    assert_eq!(ran.spans.len(), 2);
    let closed = phases(ran.samples.text())[2].end_us;
    let gap = GAP_S * 1_000_000;
    let ahead = held(closed + gap);
    assert_eq!(ahead.cut.map(|cut| cut.what).as_deref(), Some("limit"));
    let behind = held(closed + gap + STEP_US);
    assert_eq!(behind.cut.map(|cut| cut.what).as_deref(), Some(stayed));
}

/// The pass is read at the steps inside the capture `saturation`: a pass that an unrecorded insertion releases midway through that span leaves it with time in flight and time released, and the steady whole in flight.
#[test]
fn a_pass_released_inside_the_saturation_splits_that_span_between_in_flight_and_released() {
    let release: fn(&Storage<TestPlatform>) = |storage| {
        cell_form::membership(storage).unwrap().joined(false);
    };
    let plan = plan();
    let whole = played(&plan, &Dir::new()).0;
    let closed = &phases(whole.samples.text())[2];
    let midway = closed.begin_us + (closed.end_us - closed.begin_us) / 2;
    let (ran, _) = hooked(&plan, &Dir::new(), midway, release);
    let [steady, saturation] = ran.spans.as_slice() else {
        panic!("{:?}", ran.spans);
    };
    let flown = Flight {
        in_flight_us: steady.length_us - STEP_US,
        released_us: 0,
    };
    assert_eq!(steady.flight, flown);
    let Flight {
        in_flight_us,
        released_us,
    } = saturation.flight;
    assert!(in_flight_us > 0 && released_us > 0, "{saturation:?}");
    assert_eq!(in_flight_us + released_us, saturation.length_us);
    assert!(steady.held() && !saturation.held() && !ran.stands());
}

/// The steady span counts the pass in flight from the clock's first reading behind the pass's start, and not from its own opening reading, which is taken ahead of the start. On a clock whose reading behind the start comes late, the time up to that reading is credited to no word: the span's time in flight is its length less that time, with none released, and where that time passes 5 percent of the span the span is not held and the capture arm stands down by the share rule, with no cut. On the plain clock the same tenure stands.
#[test]
fn the_steady_span_counts_in_flight_from_the_reading_behind_the_pass_s_start() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let plain = played(&plan, &Dir::new()).0;
    let opened_us = phases(plain.samples.text())[1].begin_us;
    assert!(
        plain.stands(),
        "premise: the tenure stands on the plain clock"
    );
    let late = |late_us: u64| {
        let dir = Dir::new();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let now = Cell::new(FIRST_US);
        // The reading directly behind the one the steady span opens with is the one behind the pass's start.
        let ran = captured(&mut sim, dir.path(), &plan, &tape, || {
            let behind_start = now.get() == opened_us;
            now.set(now.get() + STEP_US + if behind_start { late_us } else { 0 });
            Some(now.get())
        });
        assert_eq!(ran.cut, None, "{late_us}");
        assert_eq!(phases(ran.samples.text())[1].begin_us, opened_us);
        ran
    };
    for late_us in [0, 1_000, 200_000] {
        let ran = late(late_us);
        let steady = &ran.spans[0];
        let flown = Flight {
            in_flight_us: steady.length_us - STEP_US - late_us,
            released_us: 0,
        };
        assert_eq!(steady.flight, flown, "{late_us}: {steady:?}");
        let share = (steady.length_us * SHARE_PERCENT).div_ceil(100);
        let held = flown.in_flight_us >= share;
        assert_eq!((steady.held(), ran.stands()), (held, held), "{late_us}");
        assert_eq!(
            held,
            late_us < 200_000,
            "premise: the last reading passes the share"
        );
        assert!(ran.spans[1].held(), "the saturation opens behind the start");
    }
}

/// A pass that an abandonment ends, and a pass that an unrecorded insertion releases, each leave the capture arm standing down: the pass's word leaves in flight at the read behind the change, so neither span holds its share, and the pass ends early at its next unit write, behind the saturation. The tenure itself runs to its stop with a whole samples file.
#[test]
fn a_pass_that_ends_early_or_is_released_stands_the_capture_arm_down() {
    let abandon: fn(&Storage<TestPlatform>) = |storage| {
        cell_form::membership(storage).unwrap().abandon();
    };
    let release: fn(&Storage<TestPlatform>) = |storage| {
        cell_form::membership(storage).unwrap().joined(false);
    };
    let whole = {
        let (plan, dir) = (plan(), Dir::new());
        played(&plan, &dir).0.spans
    };
    let mid_steady = FIRST_US + 600_000;
    for (hook, word, released) in [(abandon, "Abandoned", false), (release, "Released", true)] {
        let (plan, dir) = (plan(), Dir::new());
        let (ran, stops) = hooked(&plan, &dir, mid_steady, hook);
        let cut = ran.cut.as_ref().map(|cut| cut.what.clone());
        assert_eq!(cut, Some(format!("capture-unit 0: {word}")), "{word}");
        assert!(
            ran.samples.whole() && stops == 2,
            "{word}: the tenure ran to its stop"
        );
        assert!(!ran.intact && !ran.stands(), "{word}");
        let [steady, saturation] = ran.spans.as_slice() else {
            panic!("{word}: {:?}", ran.spans);
        };
        let lengths = (steady.length_us, saturation.length_us);
        assert_eq!(lengths, (whole[0].length_us, whole[1].length_us), "{word}");
        let flown = steady.flight.in_flight_us;
        assert!(
            flown > 0 && flown * 100 < steady.length_us * SHARE_PERCENT,
            "{word}: {steady:?}"
        );
        assert_eq!(saturation.flight.in_flight_us, 0, "{word}");
        let behind = (steady.flight.released_us > 0, saturation.flight.released_us);
        let expected = match released {
            true => (true, saturation.length_us),
            false => (false, 0),
        };
        assert_eq!(behind, expected, "{word}: {:?}", ran.spans);
        assert!(!steady.held() && !saturation.held(), "{word}");
    }
}

/// A volume that is closed inside the capture `steady` admits no unit command again: the pass ends early behind the close, at its first unit's write and ahead of that write's pace, so it stood in flight for under its share of the steady. That span is not held by the share rule, so the capture arm stands down and the run prints no line of it. The closed volume refuses the gets behind the close, which cuts the tenure behind the steady.
#[test]
fn a_volume_closed_inside_the_steady_ends_the_pass_early_and_the_steady_is_not_held() {
    let (plan, dir) = (plan(), Dir::new());
    let (ran, _) = closed(&plan, &dir, FIRST_US + 600_000);
    let [steady] = ran.spans.as_slice() else {
        panic!("{:?} {:?}", ran.cut, ran.spans);
    };
    let Flight {
        in_flight_us,
        released_us,
    } = steady.flight;
    assert!(
        in_flight_us > 0 && in_flight_us * 100 < steady.length_us * SHARE_PERCENT,
        "{steady:?}"
    );
    assert!(released_us == 0 && !steady.held(), "{steady:?}");
    assert!(ran.cut.is_some() && !ran.intact && !ran.stands());
}

/// A stand over a simulated rig that records each stretch and each draw, and hands the rig a session only in its draw, so an open with no draw ahead of it finds none.
struct Drawn<'a> {
    sim: Sim<'a>,
    calls: Vec<&'static str>,
    refuses: bool,
}

impl<'a> Stand<'a> for Drawn<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.calls.push(match stretch {
            Stretch::Zero => "zero",
            Stretch::Serve => "serve",
        });
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.calls.push("draw");
        if self.refuses {
            return Err(Cut::new("draw refused"));
        }
        self.sim.drawn = None;
        let session = self.sim.authority();
        self.sim.drawn = Some(VecDeque::from([session]));
        Ok(())
    }
}

/// The tenure draws its open's session between its zeroing and its open: the stretches and the draw run in that order, the cold open takes the session the draw brought, and a draw that refuses cuts the tenure there with no open.
#[test]
fn the_capture_tenure_draws_its_session_between_its_zeroing_and_its_open() {
    let (plan, dir) = (plan(), Dir::new());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let drawing = |refuses: bool| {
        let mut sim = Sim::shaped(&arena, &plan.shape);
        sim.drawn = Some(VecDeque::new());
        let mut stand = Drawn {
            sim,
            calls: Vec::new(),
            refuses,
        };
        let ran = clocked(&mut stand, &plan, dir.path(), &Cell::new(FIRST_US));
        let left = stand.sim.drawn.as_ref().map(VecDeque::len);
        (ran, stand.calls, left)
    };
    let (ran, calls, left) = drawing(false);
    assert_eq!(calls, ["zero", "draw", "serve"]);
    assert_eq!(ran.cut, None);
    assert_eq!(ran.open.as_ref().map(|open| open.open), Some(Opened::Cold));
    assert_eq!(left, Some(0), "the open took the session the draw brought");

    let (ran, calls, _) = drawing(true);
    assert_eq!(calls, ["zero", "draw"]);
    assert_eq!(ran.cut, Some(Cut::new("draw refused")));
    assert!(ran.open.is_none());
}

/// A stand over a simulated rig whose draw leaves an owner file in `dir`, which no draw of the cell does.
struct Planting<'a> {
    sim: Sim<'a>,
    dir: PathBuf,
}

impl<'a> Stand<'a> for Planting<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        std::fs::write(self.dir.join(state::OWNER), "an owner file\n").unwrap();
        Ok(())
    }
}

/// The capture tenure opens cold behind its zeroing or not at all: an owner file that stands in its directory at the open, here one its stand's draw left, cuts the tenure at the open's admission. The open takes no session and attaches no driver, and the owner file stays as it stood.
#[test]
fn an_owner_file_at_the_open_cuts_the_capture_tenure_ahead_of_its_attach() {
    let (plan, dir) = (plan(), Dir::new());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Planting {
        sim: Sim::shaped(&arena, &plan.shape),
        dir: dir.path().to_owned(),
    };
    let ran = clocked(&mut stand, &plan, dir.path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, Some(Cut::new(OWNED)));
    let open = ran.open.as_ref().unwrap();
    assert_eq!(
        (open.open, open.owner_file, open.session),
        (Opened::Refused, true, None)
    );
    assert_eq!(stand.sim.stops, 1, "the zeroing's driver alone");
    let kept = std::fs::read_to_string(dir.path().join(state::OWNER));
    assert_eq!(kept.ok().as_deref(), Some("an owner file\n"));
    assert!(!ran.stands() && ran.spans.is_empty());
}

/// A stand over a simulated rig that admits `held` for whatever directory it is given.
struct Elsewhere<'a> {
    sim: Sim<'a>,
    held: PathBuf,
}

impl<'a> Stand<'a> for Elsewhere<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        None
    }

    fn admits(&self, _: &Path) -> Result<PathBuf, Cut> {
        Ok(self.held.clone())
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Ok(())
    }
}

/// The tenure's zeroing and its open act in the directory its stand admits and in no other: of an owner file in the directory the tenure was given and one in the admitted directory, the zeroing removes the admitted directory's alone, and the open finds none.
#[test]
fn the_capture_tenure_zeroes_and_opens_in_the_directory_its_stand_admits() {
    let (plan, given, held) = (plan(), Dir::new(), Dir::new());
    let owner = |dir: &Dir| dir.path().join(state::OWNER);
    for dir in [&given, &held] {
        std::fs::write(owner(dir), "an owner file\n").unwrap();
    }
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Elsewhere {
        sim: Sim::shaped(&arena, &plan.shape),
        held: held.path().to_owned(),
    };
    let ran = clocked(&mut stand, &plan, given.path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, None);
    let open = ran.open.as_ref().unwrap();
    assert_eq!((open.open, open.owner_file), (Opened::Cold, false));
    let kept = std::fs::read_to_string(owner(&given)).map_err(|error| error.kind());
    assert_eq!(
        kept.as_deref(),
        Ok("an owner file\n"),
        "the directory it was given"
    );
    let removed = std::fs::symlink_metadata(owner(&held)).map_err(|error| error.kind());
    assert_eq!(
        removed.err(),
        Some(std::io::ErrorKind::NotFound),
        "the admitted directory"
    );
}

/// One entry below a directory: its path from there, its inode number, its mode and, for a file, its bytes.
pub(in super::super) type Entry = (PathBuf, u64, u32, Option<Vec<u8>>);

/// Every entry below `dir`, in path order.
pub(in super::super) fn entries(dir: &Path) -> Vec<Entry> {
    use std::os::unix::fs::MetadataExt;
    let (mut found, mut levels) = (Vec::new(), vec![dir.to_owned()]);
    while let Some(level) = levels.pop() {
        for entry in std::fs::read_dir(&level).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let bytes = meta.is_file().then(|| std::fs::read(&path).unwrap());
            let below = path.strip_prefix(dir).unwrap().to_owned();
            found.push((below, meta.ino(), meta.mode() & 0o7777, bytes));
            if meta.is_dir() {
                levels.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The names in `dir`, in order.
pub(in super::super) fn names(dir: &Path) -> Vec<String> {
    let listed = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = listed
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Gives `dir` what a cell's state directory holds between two runs: an owner file, which is no canonical one, and a soak store of one record, each with `word` in its bytes.
pub(in super::super) fn furnished(dir: &Path, word: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(dir.join(state::OWNER), format!("{word}: an owner file\n")).unwrap();
    let store = dir.join(crate::soak::STORE_DIR);
    std::fs::create_dir(&store).unwrap();
    std::fs::write(store.join("watermark"), format!("{word}\n")).unwrap();
    for (path, mode) in [(store.clone(), 0o700), (store.join("watermark"), 0o600)] {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    }
}

/// Puts an entry that is no record of a store into the soak store of `dir`, so the cell's admission of that store refuses it.
pub(super) fn spoiled(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let entry = dir.join(crate::soak::STORE_DIR).join("not-a-record");
    std::fs::write(&entry, "no record\n").unwrap();
    std::fs::set_permissions(entry, PermissionsExt::from_mode(0o600)).unwrap();
}

/// The cell's refusal of a soak store that [`spoiled`] made.
pub(super) const SPOILED: &str = "soak-store holds not-a-record, which is no record of the store";

/// A stand over a simulated rig that holds the owner lock of its state directory, as the stand over a bound volume does, and names each stretch and each draw it is asked for in `calls`. It states its lock and no directory: asked for one it would give the name, as a stand with no lock does. Its draw refuses, as the cell's draw does, a state path that leads to another directory than the one the lock holds, and runs `behind` at the end of a draw that passed.
struct Locked<'a, 'l> {
    sim: Sim<'a>,
    lock: &'l OwnerLock,
    named: &'l Path,
    behind: Option<&'l dyn Fn()>,
    calls: Vec<&'static str>,
}

impl<'a> Stand<'a> for Locked<'a, '_> {
    fn lock(&self) -> Option<&OwnerLock> {
        Some(self.lock)
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.calls.push(match stretch {
            Stretch::Zero => "zero",
            Stretch::Serve => "serve",
        });
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.calls.push("draw");
        binding::state_held(Some(self.lock), self.named).map_err(Cut::new)?;
        if let Some(behind) = self.behind.take() {
            behind();
        }
        Ok(())
    }
}

/// Where another directory takes the state directory's path: ahead of the tenure, at one clock reading of the tenure, counted from 1, or at the end of the tenure's draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Swap {
    Ahead,
    Reading(u32),
    Drawn,
}

/// What a tenure with a swap left.
pub(super) struct Swapped {
    pub(super) ran: Captured,
    /// The stretches and the draws the tenure asked its stand for, in order.
    pub(super) calls: Vec<&'static str>,
    /// The simulated rig's count of stopped drivers.
    pub(super) stops: u32,
    /// Whether the held directory's owner file stood at the swap.
    pub(super) owner_at_swap: bool,
    /// The entries of the other directory ahead of the swap, and of the directory at the state directory's path behind the tenure.
    pub(super) other: (Vec<Entry>, Vec<Entry>),
    /// The names in the directory the lock holds, ahead of the tenure and behind it.
    pub(super) held: (Vec<String>, Vec<String>),
}

/// A swap of two directories that its drop undoes as far as the swap got, on a return and on an unwind. [`swap`](Self::swap) parks the directory at `dir` at `moved` and then puts `other` at `dir`, each by a move that replaces nothing, and counts the moves it made. The drop takes those moves back, the last first: the directory at `dir` goes back to `other` where both were made, and the one parked at `moved` back to `dir` where the first was. A pair that was never swapped, and one whose first move failed, stay as they stand. `moved` is a name in a directory of the case's own, on the file system of the other two.
pub(super) struct Restored<'p> {
    dir: &'p Path,
    other: &'p Path,
    moved: &'p Path,
    made: Cell<u8>,
}

impl<'p> Restored<'p> {
    /// A pair of `dir` and `other` that parks at `moved`, with no move made.
    pub(super) fn of(dir: &'p Path, other: &'p Path, moved: &'p Path) -> Self {
        Self {
            dir,
            other,
            moved,
            made: Cell::new(0),
        }
    }

    /// Parks the directory at `dir` at `moved` and puts `other` at `dir`.
    pub(super) fn swap(&self) {
        state::aside(self.dir, self.moved).unwrap();
        self.made.set(1);
        state::aside(self.other, self.dir).unwrap();
        self.made.set(2);
    }
}

impl Drop for Restored<'_> {
    fn drop(&mut self) {
        let made = self.made.replace(0);
        let unswapped = match made {
            2 => state::aside(self.dir, self.other),
            _ => Ok(()),
        };
        let back = unswapped.and_then(|()| match made {
            0 => Ok(()),
            _ => state::aside(self.moved, self.dir),
        });
        if !std::thread::panicking() {
            back.unwrap();
        }
    }
}

/// Runs the capture tenure over a simulated stand that holds `lock`, the owner lock of the state directory `dir`. At `at` the state directory is parked in a directory of this call's own and another directory of that one private root is renamed to its path: one furnished as a cell's, and with `spoil` one whose soak store the cell's admission refuses. Behind the tenure, and on an unwind, both directories go back under their own names.
pub(super) fn swapped(dir: &Dir, lock: &OwnerLock, at: Swap, spoil: bool) -> Swapped {
    use std::os::unix::fs::PermissionsExt;
    let (plan, root) = (plan(), Dir::new());
    let (other, moved) = (root.path().join("other"), root.path().join("held"));
    std::fs::create_dir(&other).unwrap();
    std::fs::set_permissions(&other, PermissionsExt::from_mode(0o700)).unwrap();
    furnished(&other, "another cell");
    if spoil {
        spoiled(&other);
    }
    let before = (entries(&other), names(dir.path()));
    let pair = Restored::of(dir.path(), &other, &moved);
    let owner_at_swap = Cell::new(false);
    let swap = || {
        owner_at_swap.set(dir.path().join(state::OWNER).exists());
        pair.swap();
    };
    if at == Swap::Ahead {
        swap();
    }
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Locked {
        sim: Sim::shaped(&arena, &plan.shape),
        lock,
        named: dir.path(),
        behind: (at == Swap::Drawn).then_some(&swap as &dyn Fn()),
        calls: Vec::new(),
    };
    let tape = Tape::parse(TAPE).unwrap();
    let (mut readings, mut now) = (0, FIRST_US);
    let ran = captured(&mut stand, dir.path(), &plan, &tape, || {
        readings += 1;
        if at == Swap::Reading(readings) {
            swap();
        }
        now += STEP_US;
        Some(now)
    });
    let (stops, calls) = (stand.sim.stops, std::mem::take(&mut stand.calls));
    assert!(moved.exists(), "premise: the swap ran");
    let behind = (entries(dir.path()), names(&moved));
    drop(pair);
    Swapped {
        ran,
        calls,
        stops,
        owner_at_swap: owner_at_swap.get(),
        other: (before.0, behind.0),
        held: (before.1, behind.1),
    }
}

/// `names` without the owner file and the soak store: what a zeroing leaves of a furnished state directory.
pub(super) fn zeroed(names: &[String]) -> Vec<String> {
    let gone = [state::OWNER, crate::soak::STORE_DIR];
    let kept = names.iter().filter(|name| !gone.contains(&name.as_str()));
    kept.cloned().collect()
}

/// The zeroing acts in the directory its stand's owner lock holds, though the stand names no directory and would give the name if asked: the tenure takes the held form from the lock. Another private directory that takes the state directory's path behind the admission keeps every entry and byte, whether it takes the path ahead of the zeroing's admission of the store, ahead of its retirement of the owner file, or behind that retirement and ahead of its driver and its removal of the store. The held directory is the one zeroed: its owner file and its store are gone. The draw behind the zeroing refuses the path, and no open follows.
#[test]
fn a_directory_that_takes_the_path_at_the_zeroing_keeps_its_entries_and_the_held_one_is_zeroed() {
    let another = "the state directory's path names another directory than the locked one";
    for (reading, owner_stood) in [(1, true), (2, true), (3, false)] {
        let dir = Dir::new();
        furnished(dir.path(), "the locked cell");
        let lock = OwnerLock::acquire(dir.path()).unwrap();
        let found = swapped(&dir, &lock, Swap::Reading(reading), false);
        assert_eq!(found.owner_at_swap, owner_stood, "reading {reading}");
        let (before, behind) = &found.other;
        assert_eq!(
            behind, before,
            "reading {reading}: the directory at the path"
        );
        let (before, behind) = &found.held;
        assert_eq!(
            behind,
            &zeroed(before),
            "reading {reading}: the held directory"
        );
        assert_eq!(found.ran.cut, Some(Cut::new(another)), "reading {reading}");
        assert!(found.ran.open.is_none(), "reading {reading}");
        assert_eq!(found.calls, ["zero", "draw"], "reading {reading}");
        assert_eq!(
            found.stops, 1,
            "reading {reading}: the zeroing ran to its stop"
        );
    }
}

/// The zeroing's admission of the store reads the store of the held directory, not the store at the name. With the store of the directory that takes the path one the cell's admission refuses, the zeroing admits the held directory's store and runs to its stop. With the held directory's store the refused one and a sound store in the directory that takes the path, the zeroing is cut by that refusal ahead of its driver, and neither directory loses an entry. Each swap falls at the tenure's first reading, ahead of the admission of the store.
#[test]
fn the_zeroing_admits_the_store_of_the_held_directory_and_not_the_store_at_its_name() {
    let dir = Dir::new();
    furnished(dir.path(), "the locked cell");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let found = swapped(&dir, &lock, Swap::Reading(1), true);
    assert!(found.owner_at_swap, "the swap fell ahead of the zeroing");
    let (before, behind) = &found.other;
    assert_eq!(behind, before, "the directory at the path");
    let (before, behind) = &found.held;
    assert_eq!(behind, &zeroed(before), "the held directory");
    assert_eq!(
        (found.calls.as_slice(), found.stops),
        (&["zero", "draw"][..], 1)
    );
    drop(lock);

    let dir = Dir::new();
    furnished(dir.path(), "the locked cell");
    spoiled(dir.path());
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let kept = entries(dir.path());
    let found = swapped(&dir, &lock, Swap::Reading(1), false);
    assert_eq!(found.ran.cut, Some(Cut::new(SPOILED)));
    assert_eq!((found.calls.as_slice(), found.stops), (&["zero"][..], 0));
    let (before, behind) = &found.other;
    assert_eq!(behind, before, "the directory at the path");
    assert_eq!(entries(dir.path()), kept, "the held directory");
}

/// The open acts in the directory its stand's owner lock holds. Another private directory that takes the state directory's path at the end of the draw, behind the zeroing and ahead of the open, keeps every entry and byte, its owner file among them: the open reads no owner file, since the held directory's went with the zeroing, and opens cold there. The tenure then runs uncut to its stop.
#[test]
fn a_directory_that_takes_the_path_ahead_of_the_open_keeps_its_owner_file_and_the_open_is_the_held_one_s()
 {
    let dir = Dir::new();
    furnished(dir.path(), "the locked cell");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let found = swapped(&dir, &lock, Swap::Drawn, false);
    assert!(!found.owner_at_swap, "the zeroing ran ahead of the swap");
    let (before, behind) = &found.other;
    assert_eq!(behind, before, "the directory at the path");
    let (before, behind) = &found.held;
    assert_eq!(behind, &zeroed(before), "the held directory");
    assert_eq!(found.ran.cut, None);
    let open = found.ran.open.as_ref().unwrap();
    assert_eq!((open.open, open.owner_file), (Opened::Cold, false));
    assert_eq!(found.calls, ["zero", "draw", "serve"]);
    assert_eq!(found.stops, 2, "the zeroing's stop and the tenure's");
}

/// The held form leads through the lock's descriptor, closed by `.`, to the directory the lock holds. It refuses a directory the lock does not hold, and a name that leads to another directory than the locked one, each by the cell's words; a tenure whose state directory's name leads to another directory ahead of its admission is cut there with no stretch and no draw, and both directories keep every entry.
#[test]
fn the_held_form_leads_through_the_lock_s_descriptor_to_the_directory_it_holds() {
    use std::os::unix::fs::MetadataExt;
    let (dir, other) = (Dir::new(), Dir::new());
    furnished(dir.path(), "the locked cell");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    assert_eq!(held_form(&lock, other.path()), Err(elsewhere));
    let held = held_form(&lock, dir.path()).unwrap();
    let descriptor = binding::held_state(&lock);
    assert_eq!(
        held.to_str(),
        Some(format!("{}/.", descriptor.display()).as_str())
    );
    assert!(
        descriptor.starts_with("/proc/thread-self/fd"),
        "{descriptor:?}"
    );
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.is_dir(), meta.dev(), meta.ino())
    };
    assert_eq!(identity(&held), identity(dir.path()));

    let another =
        Cut::new("the state directory's path names another directory than the locked one");
    let kept = entries(dir.path());
    let refused = {
        let park = Dir::new();
        let moved = park.path().join("held");
        let pair = Restored::of(dir.path(), other.path(), &moved);
        pair.swap();
        held_form(&lock, dir.path())
    };
    assert_eq!(refused, Err(another.clone()));
    let found = swapped(&dir, &lock, Swap::Ahead, false);
    assert_eq!(found.ran.cut, Some(another));
    assert!(found.calls.is_empty() && found.stops == 0 && found.ran.open.is_none());
    let (before, behind) = &found.other;
    assert_eq!(behind, before, "the directory at the path");
    assert_eq!(entries(dir.path()), kept, "the held directory");
}

/// The held form judges the owner and the mode of the directory the lock holds, and of no other. The locked directory lost its private mode behind the lock's acquisition and is parked, with a private directory at its name. The cell's admission of the name reads that private directory; then a pair of renames, between that admission and the read of the name against the lock, puts the locked directory back at the name, so the name's identity is the lock's. The held form reads the owner and the mode through the lock and refuses the directory by the cell's words. With the locked directory private, the same pair of renames leaves the held form admitted.
#[test]
fn the_held_form_judges_the_directory_its_lock_holds_behind_a_pair_of_renames() {
    use std::os::unix::fs::PermissionsExt;
    let formed = |mode: u32| {
        let (dir, other, park) = (Dir::new(), Dir::new(), Dir::new());
        let lock = OwnerLock::acquire(dir.path()).unwrap();
        let mode = PermissionsExt::from_mode(mode);
        std::fs::set_permissions(dir.path(), mode).unwrap();
        let moved = park.path().join("held");
        let pair = Restored::of(dir.path(), other.path(), &moved);
        pair.swap();
        let formed = held_form_with(&lock, dir.path(), || drop(pair));
        let private = PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(dir.path(), private).unwrap();
        formed.map(|held| held == binding::held_state(&lock).join("."))
    };
    let unprivate = Cut::new("the state directory is no private directory");
    assert_eq!(formed(0o755), Err(unprivate));
    assert_eq!(formed(0o700), Ok(true));
}

/// A swap that fails is undone as far as it got. With no directory at the other name the second move fails behind the first: the swap unwinds with the state directory parked, and the pair's drop puts it back, so the directory the lock holds stands at its name again with every entry. With the parking name taken the first move fails and replaces nothing: the state directory never left its name, and the entry at the parking name stands as it stood.
#[test]
fn a_swap_that_fails_at_either_move_leaves_the_held_directory_at_its_name() {
    let (dir, park) = (Dir::new(), Dir::new());
    furnished(dir.path(), "the locked cell");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let kept = entries(dir.path());
    let (moved, absent) = (park.path().join("held"), park.path().join("absent"));
    let swap = |other: &Path| {
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Restored::of(dir.path(), other, &moved).swap();
        }));
        assert!(unwound.is_err(), "premise: the swap failed");
        assert_eq!(binding::state_held(Some(&lock), dir.path()), Ok(()));
        assert!(entries(dir.path()) == kept, "the held directory");
    };
    swap(&absent);
    assert!(!moved.exists(), "the parked directory went back");

    std::fs::create_dir(&moved).unwrap();
    std::fs::write(moved.join("taken"), "a name in use\n").unwrap();
    let taken = entries(&moved);
    let other = Dir::new();
    swap(other.path());
    assert!(entries(&moved) == taken, "the entry at the parking name");
    assert!(other.path().is_dir(), "the other directory stayed");
}

/// At its draw, `Replacing` releases its owner lock, opens `other` once, then takes the owner lock of `other`. If the open reuses the released descriptor number, the saved `held_path` resolves to `other`. `led` records the device and inode that `held_path` resolves to after the open. `pinned` counts descriptors that refer to the directory identified by `admitted` immediately after lock release.
struct Replacing<'a> {
    sim: Sim<'a>,
    lock: Option<OwnerLock>,
    other: PathBuf,
    opened: Option<std::fs::File>,
    led: Option<(u64, u64)>,
    admitted: (u64, u64),
    pinned: Option<usize>,
}

impl<'a> Stand<'a> for Replacing<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        self.lock.as_ref()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        use std::os::unix::fs::MetadataExt;
        let released = self.lock.take().expect("premise: one draw");
        let taken = held_path(&released);
        drop(released);
        self.pinned = Some(descriptors_on(self.admitted));
        self.opened = Some(std::fs::File::open(&self.other).unwrap());
        let led = std::fs::metadata(&taken).ok();
        self.led = led.map(|led| (led.dev(), led.ino()));
        let lock = OwnerLock::acquire(&self.other);
        self.lock = Some(lock.expect("premise: the other directory's lock is free"));
        Ok(())
    }
}

/// A stand that replaces its owner lock behind the tenure's admission is seen ahead of the next stretch. The stand here releases its lock at its draw and takes the lock of another private directory, with a descriptor of that directory at the number the first lock's directory stood at, so the path the tenure took at its admission leads to the other directory. The tenure is cut ahead of its open, by the words of a lock that does not hold the admitted directory, and the other directory keeps every entry and gains none: no store is made in it and no session is drawn over it. At the draw, behind the lock's release, one descriptor still stands open on the first directory, the tenure's own.
///
/// Running this test alone on one thread in a dedicated child isolates descriptor allocation. Opening `elsewhere` reuses the released lock's descriptor number because `open` selects the lowest free number. The path saved at admission then resolves to `elsewhere`. Closing a lock's sole descriptor releases the lock immediately.
#[test]
fn a_stand_that_replaces_its_lock_behind_the_admission_cuts_the_tenure_ahead_of_its_open() {
    let id = concat!(
        module_path!(),
        "::a_stand_that_replaces_its_lock_behind_the_admission_cuts_the_tenure_ahead_of_its_open",
    );
    let id = id.split_once("::").expect("a module").1;
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        let plan = plan();
        let (dir, elsewhere) = (Dir::new(), Dir::new());
        std::fs::write(elsewhere.path().join("kept"), "another cell\n").unwrap();
        let other = identity(&OwnerLock::acquire(elsewhere.path()).unwrap());
        let other = other.expect("premise: the other lock's directory");
        let before = entries(elsewhere.path());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let lock = OwnerLock::acquire(dir.path()).unwrap();
        let admitted = identity(&lock).expect("premise: the lock's directory");
        assert_ne!(admitted, other, "premise: two directories");
        let mut stand = Replacing {
            sim: Sim::shaped(&arena, &plan.shape),
            lock: Some(lock),
            other: elsewhere.path().to_owned(),
            opened: None,
            led: None,
            admitted,
            pinned: None,
        };
        let ran = clocked(&mut stand, &plan, dir.path(), &Cell::new(FIRST_US));
        assert_eq!(stand.pinned, Some(1), "the tenure's own descriptor");
        let led = "premise: the path the tenure took leads to the other directory";
        assert_eq!(stand.led, Some(other), "{led}");
        assert_eq!(ran.cut, Some(Cut::new(UNHELD)));
        assert!(ran.open.is_none() && ran.spans.is_empty());
        assert_eq!(stand.sim.stops, 1, "the zeroing's driver alone");
        assert!(entries(elsewhere.path()) == before, "the other directory");
    });
}

/// A stand over a simulated rig that states one owner lock, or none, at the first ask and another at every later ask, and names each stretch and each draw it is asked for in `calls`.
struct Changing<'a> {
    sim: Sim<'a>,
    locks: [Option<OwnerLock>; 2],
    asked: Cell<u32>,
    calls: Vec<&'static str>,
}

impl<'a> Stand<'a> for Changing<'a> {
    fn lock(&self) -> Option<&OwnerLock> {
        let asked = self.asked.replace(self.asked.get() + 1);
        self.locks[usize::from(asked > 0)].as_ref()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.calls.push(match stretch {
            Stretch::Zero => "zero",
            Stretch::Serve => "serve",
        });
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.calls.push("draw");
        Ok(())
    }
}

/// The tenure reads the directory it admits and the numbers it holds its stand's lock to from one lock, at one ask of the stand. A stand that states the lock of the admitted directory at that ask and the lock of another directory from then on is cut ahead of the zeroing, by the words of a lock that does not hold the admitted directory: it is asked for no stretch and no draw, and the other directory, furnished as a cell's, keeps every entry and byte.
#[test]
fn a_stand_that_states_another_lock_behind_the_admission_s_read_is_cut_ahead_of_the_zeroing() {
    let plan = plan();
    let (dir, elsewhere) = (Dir::new(), Dir::new());
    furnished(elsewhere.path(), "another cell");
    let locks = [dir.path(), elsewhere.path()].map(|path| OwnerLock::acquire(path).ok());
    assert!(locks.iter().all(Option::is_some), "premise: both locks");
    let before = entries(elsewhere.path());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Changing {
        sim: Sim::shaped(&arena, &plan.shape),
        locks,
        asked: Cell::new(0),
        calls: Vec::new(),
    };
    let ran = clocked(&mut stand, &plan, dir.path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, Some(Cut::new(UNHELD)));
    assert!(stand.calls.is_empty(), "{:?}", stand.calls);
    assert!(ran.open.is_none() && ran.spans.is_empty());
    assert_eq!(entries(elsewhere.path()), before, "the other directory");
    assert!(before.len() >= 3, "premise: a furnished directory");
}

/// A stand over a simulated rig whose owner lock the case changes on the stand's return from the zeroing: it states `lock`, names each stretch and each draw it is asked for in `calls`, and behind its zeroing runs `zeroed` on that lock.
struct Turned<'a, F: FnMut(&mut Option<OwnerLock>)> {
    sim: Sim<'a>,
    lock: Option<OwnerLock>,
    zeroed: F,
    calls: Vec<&'static str>,
}

impl<'a, F: FnMut(&mut Option<OwnerLock>)> Stand<'a> for Turned<'a, F> {
    fn lock(&self) -> Option<&OwnerLock> {
        self.lock.as_ref()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        arm: &mut Arm<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.calls.push(match stretch {
            Stretch::Zero => "zero",
            Stretch::Serve => "serve",
        });
        arm.stretch(&mut self.sim, stretch)?;
        if stretch == Stretch::Zero {
            (self.zeroed)(&mut self.lock);
        }
        Ok(())
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.calls.push("draw");
        Ok(())
    }
}

/// A stand that states no owner lock at the tenure's admission states none until the tenure returns. One that states the lock of another directory at its second ask is cut ahead of the zeroing and is asked for no stretch and no draw; one that takes that lock on its return from the zeroing is cut ahead of the draw. Each is cut by the words of a lock that does not hold the admitted directory, and the other directory, furnished as a cell's own, keeps every entry.
#[test]
fn a_stand_with_no_lock_at_the_admission_that_states_one_later_is_cut_ahead_of_its_next_step() {
    let plan = plan();
    let (dirs, elsewhere) = ([Dir::new(), Dir::new()], Dir::new());
    furnished(elsewhere.path(), "another cell");
    let lock = OwnerLock::acquire(elsewhere.path()).ok();
    assert!(lock.is_some(), "premise: the other directory's lock");
    let before = entries(elsewhere.path());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Changing {
        sim: Sim::shaped(&arena, &plan.shape),
        locks: [None, lock],
        asked: Cell::new(0),
        calls: Vec::new(),
    };
    let ran = clocked(&mut stand, &plan, dirs[0].path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, Some(Cut::new(UNHELD)), "at the second ask");
    assert!(stand.calls.is_empty(), "{:?}", stand.calls);
    assert!(ran.open.is_none() && ran.spans.is_empty());
    let Changing {
        locks: [_, mut lock],
        ..
    } = stand;

    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Turned {
        sim: Sim::shaped(&arena, &plan.shape),
        lock: None,
        zeroed: |held: &mut Option<OwnerLock>| *held = lock.take(),
        calls: Vec::new(),
    };
    let ran = clocked(&mut stand, &plan, dirs[1].path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, Some(Cut::new(UNHELD)), "behind the zeroing");
    assert_eq!(stand.calls, ["zero"]);
    assert!(stand.lock.is_some(), "premise: the lock was taken");
    assert!(ran.open.is_none() && ran.spans.is_empty());
    assert!(entries(elsewhere.path()) == before, "the other directory");
    assert!(before.len() >= 3, "premise: a furnished directory");
}

/// The tenure's admission takes its pin only where both of its reads of the admitted directory gave numbers and the two are equal: the read from the pin's own descriptor and the read through the lock. Two reads that both fail are no agreement: the admission is cut by the words of a lock that does not hold the admitted directory, as it is where either read fails alone and where the two give other numbers. Where both give the directory's numbers the pin is taken.
#[test]
fn an_admission_whose_two_reads_of_the_directory_both_fail_takes_no_pin() {
    let (plan, dir) = (plan(), Dir::new());
    let lock = OwnerLock::acquire(dir.path()).expect("premise: the lock");
    let held = identity(&lock).expect("premise: the lock's directory");
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let stand = Locked {
        sim: Sim::shaped(&arena, &plan.shape),
        lock: &lock,
        named: dir.path(),
        behind: None,
        calls: Vec::new(),
    };
    let pinned = |of_pin: Option<(u64, u64)>, of_lock: Option<(u64, u64)>| {
        let admitted = admitted_pinned_by(&stand, dir.path(), |_, _| (of_pin, of_lock));
        admitted.map(|(_, pin)| pin.is_some())
    };
    let other = (held.0, held.1 + 1);
    for (of_pin, of_lock) in [
        (None, None),
        (Some(held), None),
        (None, Some(held)),
        (Some(held), Some(other)),
    ] {
        let refused = Err(Cut::new(UNHELD));
        assert_eq!(pinned(of_pin, of_lock), refused, "{of_pin:?} {of_lock:?}");
    }
    assert_eq!(pinned(Some(held), Some(held)), Ok(true));
}

/// The count of this process's descriptors that stand open on the directory of the device and inode numbers `held`.
fn descriptors_on(held: (u64, u64)) -> usize {
    use std::os::unix::fs::MetadataExt;
    let open = std::fs::read_dir("/proc/self/fd").expect("the process's descriptors");
    open.filter_map(|entry| std::fs::metadata(entry.ok()?.path()).ok())
        .filter(|meta| (meta.dev(), meta.ino()) == held)
        .count()
}

/// The tenure holds a descriptor of its own on the directory it admitted through its stand's lock, from the admission until it returns. The stand here, on its return from the zeroing, releases its lock, removes the admitted directory and takes the lock of a directory made behind that removal: at that point one descriptor still stands open on the removed directory, the tenure's, so the file system hands that directory's inode to no new one. The tenure is cut ahead of the draw by the words of a lock that does not hold the admitted directory, and the new directory keeps every entry.
#[test]
fn the_tenure_keeps_a_descriptor_of_its_own_on_the_directory_it_admitted_through_a_lock() {
    let plan = plan();
    let dir = Dir::new();
    let lock = OwnerLock::acquire(dir.path()).ok();
    let admitted = lock.as_ref().and_then(identity);
    let admitted = admitted.expect("premise: the lock's directory");
    let (made, pinned) = (RefCell::new(None), Cell::new(None));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut stand = Turned {
        sim: Sim::shaped(&arena, &plan.shape),
        lock,
        zeroed: |held: &mut Option<OwnerLock>| {
            drop(held.take());
            std::fs::remove_dir_all(dir.path()).unwrap();
            pinned.set(Some(descriptors_on(admitted)));
            let fresh = Dir::new();
            furnished(fresh.path(), "another cell");
            *held = OwnerLock::acquire(fresh.path()).ok();
            let before = entries(fresh.path());
            made.replace(Some((fresh, before)));
        },
        calls: Vec::new(),
    };
    let ran = clocked(&mut stand, &plan, dir.path(), &Cell::new(FIRST_US));
    assert_eq!(ran.cut, Some(Cut::new(UNHELD)));
    assert_eq!(stand.calls, ["zero"]);
    assert_eq!(pinned.get(), Some(1), "the tenure's own descriptor");
    assert!(stand.lock.is_some(), "premise: the new directory's lock");
    let (fresh, before) = made.take().expect("premise: the zeroing returned");
    assert!(entries(fresh.path()) == before, "the new directory");
    assert!(ran.open.is_none() && ran.spans.is_empty());
}

/// A case's state directory stands in a root of the case's own, of mode 0700, under the base the cases' directories are given, which the check of such a base takes, so a case that moves the directory away vacates a name that no other user can take. The drop removes that root by its name: with the state directory moved into another case's root, the first root goes and the moved directory stays where it was put.
#[test]
fn a_case_s_state_directory_stands_in_a_root_of_its_own_that_the_drop_removes() {
    use std::os::unix::fs::MetadataExt;
    let (dir, park) = (Dir::new(), Dir::new());
    let state = dir.path().to_owned();
    let root = state.parent().expect("a root").to_owned();
    let base = cell_form::scratch_base();
    assert_eq!(root.parent(), Some(base.as_path()), "the root's place");
    assert_eq!(cell_form::scratch_checked(&base), Ok(base.clone()));
    for own in [&root, &state] {
        let meta = std::fs::symlink_metadata(own).unwrap();
        assert!(meta.is_dir() && meta.mode() & 0o7777 == 0o700, "{own:?}");
    }
    assert_ne!(park.path().parent(), Some(root.as_path()), "a root each");
    let moved = park.path().join("held");
    std::fs::write(state.join("kept"), "the case's\n").unwrap();
    std::fs::rename(&state, &moved).unwrap();
    drop(dir);
    assert!(!root.exists(), "the root is removed with the name vacated");
    let kept = std::fs::read_to_string(moved.join("kept")).unwrap();
    assert_eq!(kept, "the case's\n", "the directory that was moved away");
}

/// A directory of mode `mode` named `name` in the state directory `own`, for a case that hands it to [`Dir::rooted`] as a base.
fn moded(own: &Dir, name: &str, mode: u32) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let made = own.path().join(name);
    std::fs::create_dir(&made).unwrap();
    std::fs::set_permissions(&made, std::fs::Permissions::from_mode(mode)).unwrap();
    made
}

/// A case's root is made only under a base on whose way no other user can rename an entry. A base that is not sticky and has a write bit for others or for its group, and a private directory under such a base, are refused at the entry the bit stands on, with nothing made under either; a private directory of the case's own is taken, and the root stands in it. Where the case's own root stands directly below a sticky directory that its group or others can write, the rule takes that private directory only where `statx` reports the mount IDs of those two and they name one mount.
#[test]
fn a_base_that_another_user_can_write_is_refused_with_no_root_made_under_it() {
    let own = Dir::new();
    let listed = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    for (name, mode) in [("others", 0o777), ("group", 0o770)] {
        let open = moded(&own, name, mode);
        let under = open.join("private");
        std::fs::create_dir(&under).unwrap();
        assert_eq!(Dir::rooted(&open).err(), Some(open.clone()), "{name}");
        let refused = Dir::rooted(&under).err();
        assert_eq!(
            refused,
            Some(open.clone()),
            "{name}: an entry above the base"
        );
        assert_eq!((listed(&open), listed(&under)), (1, 0), "{name}");
    }
    let private = moded(&own, "private", 0o700);
    let Ok(taken) = Dir::rooted(&private) else {
        panic!("a private base is taken");
    };
    let root = taken.path().parent().expect("a root");
    assert_eq!(root.parent(), Some(private.as_path()), "the root's place");
    assert_eq!(listed(&private), 1);
}

/// The user that owns the state directory of `own`: the cases' own, which the fixture trusted when it made that directory.
fn owner_of(own: &Dir) -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(own.path()).unwrap().uid()
}

/// A root whose owner is another user than the one the fixture is told to trust is refused at the root's path, with nothing of the fixture's left under the base. The fixture reads the owner through the descriptor it opened on the root it made: told to trust another user than the cases' own, it finds its root owned by a user it does not trust, as it finds a root that a file system handed to another account, and removes that root, which is empty and its own making. A fixture that read no owner would take the root.
#[test]
fn a_root_that_another_user_than_the_trusted_one_owns_is_refused_with_nothing_left_under_the_base()
{
    let own = Dir::new();
    let private = moded(&own, "private", 0o700);
    let listed = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    let user = owner_of(&own);
    for other in [user ^ 1, user.wrapping_add(1000), u32::MAX - user] {
        assert_ne!(other, user, "premise: another user");
        let Some(refused) = Dir::rooted_for(&private, other).err() else {
            panic!("a root of user {user} is taken for user {other}");
        };
        assert_eq!(refused.parent(), Some(private.as_path()), "at the root");
        assert_eq!(listed(&private), 0, "{other}: nothing is left");
    }
}

/// The cases' own user passes: a fixture told to trust the user that owns the cases' directories takes the root it makes. The descriptor it holds is on the directory at the root's name, both directories are that user's and of mode 0700, and the drop leaves nothing under the base.
#[test]
fn a_root_that_the_trusted_user_owns_is_taken_and_held_by_its_descriptor() {
    use std::os::unix::fs::MetadataExt;
    let own = Dir::new();
    let private = moded(&own, "private", 0o700);
    let user = owner_of(&own);
    let Ok(taken) = Dir::rooted_for(&private, user) else {
        panic!("the cases' own user is trusted");
    };
    let root = taken.path().parent().expect("a root").to_owned();
    assert_eq!(root.parent(), Some(private.as_path()), "the root's place");
    let (named, held) = (
        std::fs::symlink_metadata(&root).unwrap(),
        taken.held.metadata().unwrap(),
    );
    assert_eq!((named.dev(), named.ino()), (held.dev(), held.ino()));
    for made in [root.as_path(), taken.path()] {
        let meta = std::fs::symlink_metadata(made).unwrap();
        assert!(meta.is_dir() && meta.uid() == user, "{made:?}");
        assert_eq!(meta.mode() & 0o7777, 0o700, "{made:?}");
    }
    drop(taken);
    assert_eq!(std::fs::read_dir(&private).unwrap().count(), 0);
}

/// The fixture removes only what stands in the root it made and that root itself. With the root moved aside and another directory at its name, the removal empties the root through its descriptor, wherever it stands by then, and leaves the directory at the name with what it holds, with an error: an entry that took the root's name is not the fixture's making.
#[test]
fn the_fixture_removes_no_entry_that_took_its_root_s_name() {
    let own = Dir::new();
    let private = moded(&own, "private", 0o700);
    let Ok(taken) = Dir::rooted(&private) else {
        panic!("a private base is taken");
    };
    let root = taken.path().parent().expect("a root").to_owned();
    let aside = private.join("aside");
    std::fs::write(taken.path().join("left"), "the case's\n").unwrap();
    std::fs::rename(&root, &aside).unwrap();
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("kept"), "another's\n").unwrap();
    assert!(taken.removed().is_err(), "the name holds another entry");
    let kept = std::fs::read_to_string(root.join("kept")).unwrap();
    assert_eq!(kept, "another's\n", "the entry at the root's name");
    let emptied = std::fs::read_dir(&aside).unwrap().count();
    assert_eq!(emptied, 0, "the root, emptied where it stands");
    // The root goes back to its name, so the drop finds what it made there.
    std::fs::remove_dir_all(&root).unwrap();
    std::fs::rename(&aside, &root).unwrap();
}

/// A root that holds an entry when the fixture takes it is refused with the root's path and stays as it stands. The fixture names its root a second time behind the `mkdir` that made it, and nothing ties the directory behind that descriptor to the one it made: an account that a file system handed the new entry to can move a directory of the trusted user to the name in between. Here a directory of the trusted user that holds one file stands at the name the fixture takes: the fixture makes no state directory in it and writes nothing in it, and the file, with its bytes, and the directory at its name stand behind the refusal. The control is an empty directory of the trusted user at a name: it is taken as the root the fixture made is, the state directory is made in it, and the drop removes it. A fixture that read no entries would take the first directory as well, and its drop would remove the file and then the directory.
#[test]
fn a_root_that_holds_an_entry_when_the_fixture_takes_it_is_refused_and_stays_as_it_stands() {
    use std::os::unix::fs::MetadataExt;
    let own = Dir::new();
    let user = owner_of(&own);
    let numbers = |dir: &Path| {
        let meta = std::fs::symlink_metadata(dir).ok();
        meta.map(|meta| (meta.dev(), meta.ino()))
    };
    let full = moded(&own, "full", 0o700);
    std::fs::write(full.join("kept"), "another's\n").unwrap();
    let stood = (numbers(&full), entries(&full));
    assert!(stood.0.is_some() && stood.1.len() == 1, "premise: one file");
    let refused = Dir::taken(full.clone(), user).err();
    let kept = std::fs::read_to_string(full.join("kept")).ok();
    assert_eq!(kept.as_deref(), Some("another's\n"), "the file's bytes");
    assert_eq!(refused, Some(full.clone()), "refused at the root's path");
    let stands = (numbers(&full), entries(&full));
    assert!(stands == stood, "the directory at its name and its file");

    let empty = moded(&own, "empty", 0o700);
    let made = numbers(&empty);
    let Ok(taken) = Dir::taken(empty.clone(), user) else {
        panic!("an empty directory of the trusted user is taken");
    };
    let held = taken.held.metadata().unwrap();
    assert_eq!(Some((held.dev(), held.ino())), made, "the one at the name");
    assert_eq!(taken.path(), empty.join("state"));
    assert_eq!(names(&empty), ["state"], "the state directory, made in it");
    drop(taken);
    assert_eq!(numbers(&empty), None, "the drop removes the root it took");
    assert_eq!(names(own.path()), ["full"], "the refused root stays");
}

/// The root and the state directory hold mode 0700 and no bit more under a base that hands its group down, where a directory is made with the set-group-ID bit of the one it is made in.
#[test]
fn a_case_s_two_directories_hold_mode_0700_under_a_base_that_hands_its_group_down() {
    use std::os::unix::fs::MetadataExt;
    let own = Dir::new();
    let handing = moded(&own, "handing", 0o2700);
    let mode = |dir: &Path| std::fs::symlink_metadata(dir).unwrap().mode() & 0o7777;
    assert_eq!(mode(&handing), 0o2700, "premise: the base holds the bit");
    let Ok(under) = Dir::rooted(&handing) else {
        panic!("a private base is taken");
    };
    let root = under.path().parent().expect("a root");
    assert_eq!((mode(root), mode(under.path())), (0o700, 0o700));
}

/// A span holds where the pass stood in flight for 95 percent of it or more and released for none of it, and a span of no length holds no share: it is not held, where a span of one microsecond with the pass in flight for that microsecond and released for none is.
#[test]
fn a_span_holds_at_95_percent_in_flight_and_no_released_time() {
    let sized = |length_us: u64, in_flight_us: u64, released_us: u64| Spanned {
        phase: "steady",
        length_us,
        flight: Flight {
            in_flight_us,
            released_us,
        },
        rows: Counted::default(),
        cpu_us: None,
    };
    let span = |in_flight_us: u64, released_us: u64| sized(1_000_000, in_flight_us, released_us);
    assert_eq!(SHARE_PERCENT, 95);
    assert!(span(1_000_000, 0).held() && span(950_000, 0).held());
    assert!(!span(949_999, 0).held() && !span(0, 0).held());
    assert!(!span(1_000_000, 1).held() && !span(950_000, 50_000).held());
    assert!(!sized(0, 0, 0).held(), "a span of no length is not held");
    assert!(
        sized(1, 1, 0).held(),
        "a span of one microsecond, in flight for it and released for none"
    );
    assert!(!sized(1, 0, 0).held() && !sized(1, 1, 1).held());
}

/// A capture tenure that ran whole and intact, one of whose spans has no length, does not stand: the arm's lines are withheld by the share rule. The same tenure with that span one microsecond long, in flight for it and released for none, stands.
#[test]
fn a_capture_span_of_no_length_stands_the_capture_arm_down() {
    let (plan, dir) = (plan(), Dir::new());
    let mut ran = played(&plan, &dir).0;
    assert!(ran.stands(), "premise: a tenure that stands");
    let whole = ran.spans[0];
    let flown = |in_flight_us| Flight {
        in_flight_us,
        released_us: 0,
    };
    (ran.spans[0].length_us, ran.spans[0].flight) = (0, flown(0));
    assert!(ran.cut.is_none() && ran.intact && ran.samples.whole());
    assert!(!ran.stands(), "a span of no length");
    (ran.spans[0].length_us, ran.spans[0].flight) = (1, flown(1));
    assert!(ran.stands(), "a span of one microsecond held whole");
    ran.spans[0] = whole;
    assert!(ran.stands());
}

/// A span's rows are counted where the timed loop hands each one over: `completed` counts every row, and `hits`, `refused` and `failed` the gets answered with a hit, refused and failed. The rows here hold four hits, three misses, two refused gets and one failed, so that no count stands for another and a missed get is told from each. A get that missed and the fill it queued, where the fill was acknowledged, are rows of `completed` alone. A fill that the cache refused, and one that ended in an error, count under `fills_refused` and `fills_failed` beside `completed`, and under no count of a get.
#[test]
fn a_span_s_count_holds_every_row_and_its_hits_refused_and_failed_gets_apart() {
    let mut rows = Counted::default();
    let gets = [
        (Outcome::Hit, 4),
        (Outcome::Miss, 3),
        (Outcome::Refused, 2),
        (Outcome::Error, 1),
    ];
    for (outcome, times) in gets {
        for _ in 0..times {
            rows.row(Op::Get, outcome);
        }
    }
    rows.row(Op::Fill, Outcome::Acked);
    let counted = Counted {
        completed: 11,
        hits: 4,
        refused: 2,
        failed: 1,
        ..Counted::default()
    };
    assert_eq!(rows, counted);
    for outcome in [Outcome::Refused, Outcome::Error] {
        rows.row(Op::Fill, outcome);
    }
    let fills = Counted {
        completed: 13,
        fills_refused: 1,
        fills_failed: 1,
        ..counted
    };
    assert_eq!(rows, fills, "a fill refused or failed is no get");
}

/// After the first `steady` hit, the hook exhausts the cache's lease credits so the cache refuses the second get. The `third_us` cutoff lets capture record the refusal before the `clock` cut. `cut_span` retains the phase and outcome counts; the sample text retains the corresponding rows.
#[test]
fn a_cut_capture_span_keeps_its_phase_and_its_refused_get_beside_the_closed_spans() {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let whole = played(&plan, &Dir::new()).0;
    assert_eq!(whole.cut_span, None, "a tenure whose spans both closed");
    let steady = &phases(whole.samples.text())[1];
    let (first_end_us, second_us, third_us) =
        (steady.rows[0].2, steady.rows[1].0, steady.rows[2].0);
    assert!(
        first_end_us + 2 * STEP_US < second_us && second_us + 2 * STEP_US < third_us,
        "premise: the first get ends ahead of the second one's time, and that ahead of the third's"
    );
    let spend: fn(&Storage<TestPlatform>) = |storage| {
        let mut reader = storage.register().expect("premise: a second reader");
        for key in 0..8 {
            while let Ok(lease) = reader.lookup(&key_bytes(key), TRIES, &mut budget()) {
                std::mem::forget(lease);
            }
        }
        std::mem::forget(reader);
    };
    let (dir, now) = (Dir::new(), Cell::new(FIRST_US));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: first_end_us + STEP_US,
        hook: Some(spend),
        close_us: None,
    };
    let ran = captured(&mut rig, dir.path(), &plan, &tape, || {
        if now.get() >= third_us {
            return None;
        }
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(cut, Some("clock"));
    let counted = Counted {
        completed: 2,
        hits: 1,
        refused: 1,
        ..Counted::default()
    };
    let cut_span = CutSpan {
        phase: "steady",
        rows: counted,
        drained_hits: 0,
    };
    assert_eq!(ran.cut_span, Some(cut_span), "no hit from draining");
    assert!(ran.spans.is_empty() && !ran.stands() && !ran.samples.whole());
    let text = ran.samples.text();
    let cut_steady = &phases(text)[1];
    let taken: Vec<(&str, &str)> = (cut_steady.rows.iter())
        .map(|row| (row.3.as_str(), row.5.as_str()))
        .collect();
    assert_eq!(
        (cut_steady.word.as_str(), taken.as_slice()),
        ("steady", &[("get", "hit"), ("get", "refused")][..]),
        "{text}"
    );
}

#[test]
fn a_capture_span_whose_closing_line_the_samples_refuse_keeps_its_count() {
    let whole = played(&plan(), &Dir::new()).0;
    let text = whole.samples.text();
    let closing = "{\"phase\":\"steady\",\"end_us\":";
    let rows_end = text.find(closing).expect("premise: a closed steady");
    let limited = Plan {
        samples_limit: rows_end as u64,
        ..plan()
    };
    let ran = played(&limited, &Dir::new()).0;
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    let passed = format!("samples: the file would pass {rows_end} bytes");
    assert_eq!(cut, Some(passed.as_str()));
    let rows = whole.spans[0].rows;
    assert!(rows.completed > 0, "premise: a steady of some rows");
    let cut_span = CutSpan {
        phase: "steady",
        rows,
        drained_hits: 0,
    };
    assert_eq!(ran.cut_span, Some(cut_span));
    assert!(ran.spans.is_empty() && !ran.samples.whole());
    assert_eq!(
        ran.samples.text(),
        &text[..rows_end],
        "the rows are written"
    );
}

/// What a span's timed loop left states the span's hits that reported from the draining state whatever ended the loop. The count is read once on each road: a loop that another cause cut, the clock here, keeps that cut and states the count beside the rows it sampled; a loop that ran to its end with such a hit is cut with the count's own words and states it; and a loop with no such hit states 0 on both roads and returns the span's end with its rows. No simulated rig of this module's cases delivers a hit from the draining state, so the case holds the count at the function that reads it behind the loop.
#[test]
fn a_span_s_hits_from_the_draining_state_are_stated_whatever_ended_its_timed_loop() {
    let rows = Counted {
        completed: 3,
        hits: 2,
        refused: 1,
        ..Counted::default()
    };
    let open = |drained_hits| CutSpan {
        phase: "saturation",
        rows,
        drained_hits,
    };
    let reads = Cell::new(0);
    let drained = |hits: u64| {
        let reads = &reads;
        move || {
            reads.set(reads.get() + 1);
            hits
        }
    };
    let clock = || Err(Cut::new("clock"));
    let what = |ended: Result<(u64, Counted), Cut>| ended.map_err(|cut| cut.what);

    let (span, ended) = looped("saturation", clock(), rows, drained(2));
    assert_eq!(span, open(2), "a hit from draining ahead of another cut");
    assert_eq!(what(ended), Err("clock".to_owned()), "the first cause");
    let (span, ended) = looped("saturation", clock(), rows, drained(0));
    assert_eq!((span, what(ended)), (open(0), Err("clock".to_owned())));

    let (span, ended) = looped("saturation", Ok(77), rows, drained(1));
    let reported = "saturation: 1 of its hits reported from the draining state";
    assert_eq!((span, what(ended)), (open(1), Err(reported.to_owned())));
    let (span, ended) = looped("saturation", Ok(77), rows, drained(0));
    assert_eq!((span, what(ended)), (open(0), Ok((77, rows))));
    assert_eq!(reads.get(), 4, "one read of the count on each road");
}

/// A stand-in for the cell's operations over which the timed loop ends two gets in one batch. Each get it is handed stays in flight, and the first settle behind the second start ends both, with the outcomes of `ended` in their order. `drained_hits` counts each hit of that batch as one delivered from the draining state, where the stand-in hands the batch over: the cell's operations count such a hit at the same place, ahead of the loop's reading of the batch.
struct Batched {
    ended: [Outcome; 2],
    in_flight: u64,
    drained_hits: u64,
}

impl Ops for Batched {
    fn start(&mut self, _: u64, _: Request) -> Option<Outcome> {
        self.in_flight += 1;
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        if self.in_flight == 2 {
            self.in_flight = 0;
            ended.extend((0..).zip(self.ended));
            let hits = self
                .ended
                .iter()
                .filter(|outcome| **outcome == Outcome::Hit);
            self.drained_hits += hits.count() as u64;
        }
    }
}

/// The count of a span's hits from the draining state is the cell's, read behind the loop's return, and the span's rows are the loop's, sampled one by one. So a span that is cut inside a batch of ended gets can state more such hits than the hits it sampled. The cell's timed loop runs here over a stand-in whose one batch ends two gets and delivers each hit of it from the draining state, with a capture span's rule for a row: a get that missed cuts the span ahead of its count. With the missed get ahead of the hit, the loop returns at the miss and the hit stays unsampled: the span states one hit from the draining state and no hit. With the hit ahead it states one of each. A batch of two hits runs the loop to its end, where the count cuts the span with its own words and is at most the span's hits.
#[test]
fn a_span_cut_inside_a_batch_states_more_hits_from_the_draining_state_than_the_hits_it_sampled() {
    let classes = [Class {
        metadata: 0,
        body: 8,
    }];
    let get = |key| Row {
        offset_us: None,
        request: Request {
            op: Op::Get,
            key,
            version: 1,
            class: 0,
        },
    };
    let rows = [get(3), get(4)];
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(2).expect("two slots"),
        cut_us: u64::MAX,
        cut: "limit",
        phase: "steady",
        filling: false,
        ends: Ends::AtPoll,
    };
    let span = |ended: [Outcome; 2]| {
        let mut ops = Batched {
            ended,
            in_flight: 0,
            drained_hits: 0,
        };
        let mut sampled = Counted::default();
        let mut take = |sample: Sample| match (sample.op, sample.outcome) {
            (Op::Get, Outcome::Miss) => Err(Cut::new(format!(
                "steady: the get of key {} missed, and a capture span sends no fill",
                sample.key
            ))),
            (op, outcome) => {
                sampled.row(op, outcome);
                Ok(())
            }
        };
        let now = Cell::new(FIRST_US);
        let mut clock = || {
            now.set(now.get() + STEP_US);
            Some(now.get())
        };
        let rows = (&rows[..], &classes[..]);
        let ran = run(&mut ops, &mut clock, rows, Mode::Closed, bounds, &mut take);
        let (span, ended) = looped("steady", ran, sampled, || ops.drained_hits);
        (span, ended.map_err(|cut| cut.what))
    };
    let missed = |key: u64| {
        Err(format!(
            "steady: the get of key {key} missed, and a capture span sends no fill"
        ))
    };

    let (cut, ended) = span([Outcome::Miss, Outcome::Hit]);
    assert_eq!(
        ended,
        missed(3),
        "the loop returns at the batch's first row"
    );
    assert_eq!(
        cut.rows,
        Counted::default(),
        "the hit behind it is unsampled"
    );
    assert_eq!(cut.drained_hits, 1, "the cell delivered it all the same");
    assert!(cut.drained_hits > cut.rows.hits);

    let (cut, ended) = span([Outcome::Hit, Outcome::Miss]);
    assert_eq!(ended, missed(4));
    assert_eq!((cut.rows.completed, cut.rows.hits), (1, 1));
    assert_eq!(cut.drained_hits, 1, "a hit sampled ahead of the cut");

    let (whole, ended) = span([Outcome::Hit, Outcome::Hit]);
    let reported = "steady: 2 of its hits reported from the draining state";
    assert_eq!(
        ended,
        Err(reported.to_owned()),
        "a loop that ran to its end"
    );
    assert_eq!((whole.rows.completed, whole.rows.hits), (2, 2));
    assert!(whole.drained_hits <= whole.rows.hits);
}

/// A span whose reader the storage refuses is cut as `reader`: a capture span leaves its phase in `cut_span` with a count of zero rows, beside the spans that closed before it, and the load leaves `cut_span` as `None`. The storage's seam closes admission inside the thread's next registration, so each row refuses one span's reader.
#[test]
fn a_capture_span_that_cannot_make_its_reader_keeps_its_phase_with_no_row_and_the_load_keeps_none()
{
    let plan = plan();
    let plain = phases(played(&plan, &Dir::new()).0.samples.text());
    let arm: fn(&Storage<TestPlatform>) = |_| {
        let close: fn(&AtomicBool) = |closed| closed.store(true, Ordering::SeqCst);
        INTERPOSE_BEFORE_CUTOFF.set(Some(close));
    };
    let no_row = |phase| {
        Some(CutSpan {
            phase,
            rows: Counted::default(),
            drained_hits: 0,
        })
    };
    let rows = [
        (0, "load", None, &[][..]),
        (plain[0].begin_us, "steady", no_row("steady"), &[][..]),
        (
            plain[1].begin_us,
            "saturation",
            no_row("saturation"),
            &["steady"][..],
        ),
    ];
    for (at_us, span, cut_span, closed) in rows {
        let (ran, stops) = hooked(&plan, &Dir::new(), at_us, arm);
        assert!(
            INTERPOSE_BEFORE_CUTOFF.take().is_none(),
            "premise: the reader's registration of {span} closed the admission"
        );
        let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!((cut, stops), (Some("reader"), 2), "{span}");
        assert_eq!(ran.cut_span, cut_span, "{span}");
        let spans: Vec<&str> = ran.spans.iter().map(|span| span.phase).collect();
        assert_eq!(spans, closed, "the spans that closed: {span}");
        let last = phases(ran.samples.text()).pop().unwrap();
        assert_eq!(
            (last.word.as_str(), last.rows.len(), last.end_us),
            (span, 0, 0),
            "the cut span opened, took no row and has no closing line"
        );
        assert!(!ran.stands() && !ran.samples.whole(), "{span}");
    }
}

/// When a release between the last unit's write and its proof causes a proof refusal, `Captured.ended` and `capture.pass.ended` retain `capture-proof Released`. `capture.cut` records the refusal if the refusal ends the tenure. A later `limit`, `clock`, or `stop-driver` cut takes precedence in `capture.cut`. An owner cut at the limit during `steady` and a successful proof both leave `Captured.ended` empty.
#[test]
fn a_refused_proof_stands_as_the_pass_s_own_early_end_whatever_cuts_the_tenure() {
    let release: fn(&Storage<TestPlatform>) = |storage| {
        cell_form::membership(storage).unwrap().joined(false);
    };
    let tape = Tape::parse(TAPE).unwrap();
    let run = |plan: &Plan, at_us: u64, unstopped: bool, none_us: u64| {
        let (dir, now) = (Dir::new(), Cell::new(FIRST_US));
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut rig = Hooked {
            sim: Sim::shaped(&arena, &plan.shape),
            now: &now,
            at_us,
            hook: Some(release),
            close_us: None,
        };
        rig.sim.stop_refused_at = unstopped.then_some(2);
        captured(&mut rig, dir.path(), plan, &tape, || {
            if now.get() + STEP_US >= none_us {
                return None;
            }
            now.set(now.get() + STEP_US);
            Some(now.get())
        })
    };
    let stated = |ran: &Captured| {
        let cut = ran.cut.as_ref().map(|cut| cut.what.clone());
        let ended = ran.ended.as_ref().map(|ended| ended.what.clone());
        let capture = super::relay::record(ran, None, None, 3);
        assert_eq!(
            (capture["cut"].as_str(), capture["pass"]["ended"].as_str()),
            (cut.as_deref(), ended.as_deref()),
            "the record states both: {capture}"
        );
        (cut, ended)
    };
    let word = |word: &str| Some(word.to_owned());

    let whole = played(&plan(), &Dir::new()).0;
    assert_eq!(
        stated(&whole),
        (None, None),
        "a pass that ended with its proof"
    );
    let closed_us = phases(whole.samples.text())[2].end_us;
    let proof = word("capture-proof Released");
    let refused_us = (0..64)
        .map(|step| closed_us + step * STEP_US)
        .find(|&at_us| stated(&run(&plan(), at_us, false, u64::MAX)).0 == proof)
        .expect("premise: a reading between the last unit's write and the proof");
    let alone = run(&plan(), refused_us, false, u64::MAX);
    assert_eq!(
        stated(&alone),
        (proof.clone(), proof.clone()),
        "a refused proof with no tenure cut behind it"
    );
    assert!(!alone.intact && alone.spans.len() == 2 && alone.samples.whole());

    let last_us = phases(alone.samples.text())[3].begin_us;
    let limited = Plan {
        limit_us: last_us,
        ..plan()
    };
    let followed = [
        ("limit", run(&limited, refused_us, false, u64::MAX)),
        ("clock", run(&plan(), refused_us, false, last_us)),
        ("stop-driver", run(&plan(), refused_us, true, u64::MAX)),
    ];
    for (tenure, ran) in &followed {
        assert_eq!(
            stated(ran),
            (word(tenure), proof.clone()),
            "a refused proof that the tenure's {tenure} follows"
        );
        assert!(!ran.intact && !ran.stands(), "{tenure}");
    }

    let inside = Plan {
        limit_us: FIRST_US + 600_000,
        ..plan()
    };
    let owner_cut = played(&inside, &Dir::new()).0;
    assert!(owner_cut.units > 0, "premise: the pass had started");
    assert_eq!(
        stated(&owner_cut),
        (word("limit"), None),
        "a pass that its owner cut with no early end of its own"
    );
}

/// A reading at the run's limit inside a span cuts the tenure with `limit` and stops it; a plan with no slot cuts it ahead of its zeroing.
#[test]
fn the_run_s_limit_cuts_the_capture_tenure_and_a_plan_with_no_slot_starts_none() {
    let dir = Dir::new();
    let limited = Plan {
        limit_us: FIRST_US + 600_000,
        ..plan()
    };
    let (ran, stops) = played(&limited, &dir);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, stops), (Some("limit"), 2));
    assert!(!ran.stands() && !ran.intact && ran.open.is_some());
    let steady = "{\"phase\":\"steady\",\"begin_us\":";
    assert!(
        ran.spans.is_empty() && ran.samples.text().contains(steady),
        "the limit fell inside the capture steady"
    );

    let mut slotless = plan();
    slotless.shape.concurrency = 0;
    let (ran, stops) = played(&slotless, &dir);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!((cut, stops), (Some("concurrency"), 0));
    assert!(ran.open.is_none() && ran.samples.text().is_empty());
}

/// `form_functions` preserves source order and duplicates when pairing each top-level function name with the signature text from [`signature_tokens`].
///
/// # Errors
///
/// `form_functions` returns `Err` on a Rust parse error, a `cfg` or `cfg_attr` attribute or `cfg!` invocation anywhere in the parsed syntax tree, or a violation of the visibility requirement for top-level functions: `pub(crate)` for a function of the name `device`, which a run outside the module probes its volume by, and `pub(super)` for every other.
pub(in super::super) fn form_functions(source: &str) -> Result<Vec<(String, String)>, String> {
    use syn::spanned::Spanned;
    use syn::visit::Visit;
    struct Selects(Vec<&'static str>);
    impl<'ast> Visit<'ast> for Selects {
        fn visit_attribute(&mut self, attribute: &'ast syn::Attribute) {
            if attribute.path().is_ident("cfg") || attribute.path().is_ident("cfg_attr") {
                self.0.push("an attribute `cfg`");
            }
            syn::visit::visit_attribute(self, attribute);
        }
        fn visit_macro(&mut self, called: &'ast syn::Macro) {
            if called
                .path
                .segments
                .last()
                .is_some_and(|last| last.ident == "cfg")
            {
                self.0.push("a macro `cfg!`");
            }
            selects_in(called.tokens.clone(), &mut self.0);
            syn::visit::visit_macro(self, called);
        }
    }
    fn selects_in(tokens: proc_macro2::TokenStream, found: &mut Vec<&'static str>) {
        use proc_macro2::{Delimiter, TokenTree};
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let punct = |tree: Option<&TokenTree>, mark: char| matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == mark);
        for (at, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Ident(ident) if ident == "cfg" && punct(trees.get(at + 1), '!') => {
                    found.push("a macro `cfg!`");
                }
                TokenTree::Punct(hash) if hash.as_char() == '#' => {
                    let inner = usize::from(punct(trees.get(at + 1), '!'));
                    if let Some(TokenTree::Group(group)) = trees.get(at + 1 + inner)
                        && group.delimiter() == Delimiter::Bracket
                        && matches!(group.stream().into_iter().next(),
                            Some(TokenTree::Ident(name)) if name == "cfg" || name == "cfg_attr")
                    {
                        found.push("an attribute `cfg`");
                    }
                }
                TokenTree::Group(group) => selects_in(group.stream(), found),
                _ => {}
            }
        }
    }
    let file =
        syn::parse_file(source).map_err(|error| format!("the form does not parse: {error}"))?;
    let mut selects = Selects(Vec::new());
    selects.visit_file(&file);
    if let Some(first) = selects.0.first() {
        return Err(format!("the form selects by {first}"));
    }
    let mut found = Vec::new();
    for item in &file.items {
        let syn::Item::Fn(function) = item else {
            continue;
        };
        let name = function.sig.ident.to_string();
        let reach = if name == "device" { "crate" } else { "super" };
        let own = matches!(&function.vis, syn::Visibility::Restricted(to)
            if to.in_token.is_none() && to.path.is_ident(reach));
        if !own {
            return Err(format!("{name}: a function other than `pub({reach})`"));
        }
        let text = (source.get(function.sig.span().byte_range()))
            .ok_or_else(|| format!("{name}: the signature's span lies outside the form"))?;
        found.push((name, signature_tokens(text)?));
    }
    Ok(found)
}

/// `signature_tokens` returns text with proc-macro2's token spacing. Tokenization discards ordinary comments and converts doc comments to `doc` attributes. The output preserves all comma tokens except the parameter list's trailing comma.
///
/// # Errors
///
/// `signature_tokens` returns `Err` if `syn` rejects the signature or proc-macro2 rejects the text after trailing-comma removal.
pub(in super::super) fn signature_tokens(text: &str) -> Result<String, String> {
    let signature: syn::Signature =
        syn::parse_str(text).map_err(|error| format!("the signature does not parse: {error}"))?;
    let last = match &signature.variadic {
        Some(variadic) => variadic.comma,
        None => (signature.inputs.pairs().next_back())
            .and_then(|pair| pair.punct().map(|comma| **comma)),
    };
    let mut text = text.to_owned();
    if let Some(comma) = last {
        text.replace_range(comma.spans[0].byte_range(), "");
    }
    let tokens: proc_macro2::TokenStream = text
        .parse()
        .map_err(|error| format!("the signature does not tokenize: {error}"))?;
    Ok(tokens.to_string())
}

/// The extracted text includes the outer attributes of the top-level function named `name`.
pub(super) fn function_text<'s>(source: &'s str, name: &str) -> &'s str {
    use syn::spanned::Spanned;
    let file = syn::parse_file(source).expect("the form parses");
    let item =
        (file.items.iter()).find(|item| matches!(item, syn::Item::Fn(f) if f.sig.ident == name));
    &source[item.expect("the function").span().byte_range()]
}

/// `block_commented` preserves the text of the top-level function `name` in `source` as a block comment.
pub(in super::super) fn block_commented(source: &str, name: &str) -> String {
    let text = function_text(source, name);
    source.replacen(text, &format!("/*\n{text}\n*/"), 1)
}

/// `doubled` appends a second copy of the top-level function `name` to `source`.
pub(in super::super) fn doubled(source: &str, name: &str) -> String {
    format!("{source}\n{}\n", function_text(source, name))
}
