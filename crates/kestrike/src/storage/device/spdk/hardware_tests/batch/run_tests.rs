//! Batches over the cell's simulated rig: the work line by seed, row, counts and concurrency, the two lines around the counted requests, the commands of one workload at two shapes, the one draw behind the zeroing, the ways a run is cut, and the device acts of a run beside the first tenure of the cell's five-phase run.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::device::Sessions;
use super::super::cell::ops::{Class, Local, Op, Outcome, Request, content};
use super::super::cell::owner::{
    CellRig, Cut, OpenRecord, Opened, OwnerFile, Refused, Shape, Storages, admit_store, clean_stop,
    open,
};
use super::super::cell::pattern::Pattern;
use super::super::cell::phases::{Plan, five_phases};
use super::super::cell::samples::FILE_LIMIT;
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tape::Tape;
use super::super::cell::timed::{self, Bounds, Ends, Mode, Sample};
pub(super) use super::super::io2::tenure_tests::{Entry, entries};
use super::super::io2::tenure_tests::{furnished, names};
use super::given::given;
use super::given_tests::{EBS, EBS_SHA256, Inputs, pair};
use super::record;
use super::requests::{Batch, Hits, REFUSED, Row, fills, hits};
use super::run::{Bench, Ran, Runner, Stretch, held_form, refused, sent, served};
use super::sums::Room;
use crate::storage::device::sim::{Captured, Media, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, Crc32c, DeviceRange, Operation, ReadEvent, ServingAuthority, Storage,
};

mod read_back;

/// A state directory of the case's own, removed with its entries when the case ends. It stands under the base of [`crate::bind::fixture::temp_base`]: the base that the crate's checked selection returns for the running user, the canonical temporary directory where the rule admits it and else the fallback under `HOME`, or a disk directory under `HOME` where that base is on tmpfs or ramfs and `HOME` gives one. So its path is absolute whatever the temporary directory's is, as the owner's zeroing and open ask of a state directory. Where the rule admits neither base, `new` panics with the selection's refusal and makes no state directory.
/// This `Scratch` stays apart from the tools crate's checked helper: that helper is test-build code of the
/// tools crate, and this crate has no dependency edge to it.
pub(super) struct Scratch(PathBuf);

impl Scratch {
    pub(super) fn new() -> Self {
        let base = crate::bind::fixture::temp_base();
        Self(crate::scratch::own_dir(&base, "batch", 0o700))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Under a temporary directory of mode 0777, which the crate's rule refuses on every host, `Scratch::new` makes its directory under the selection's home fallback. In a child whose home is relative it panics with the refusal that the selection gives for that directory and no home. The home is a private directory of the case's own, and the caller's `HOME` where the rule refuses that one, as it does below a sticky temporary directory; the first child is given the home that the case took. Each child's reports are compared whole, and behind both children the refused directory holds no entry and keeps its pinned modification time, which an entry made there and removed would move. So the case rejects a base taken from the temporary directory as spelled, a constructor that takes a place of its own where the selection refuses, and one that makes its directory ahead of the check.
#[test]
fn a_state_directory_stands_under_the_home_fallback_of_a_refused_temporary_directory_or_ends_in_the_refusal()
 {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::time::{Duration, Instant, UNIX_EPOCH};
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::run_tests::",
        "a_state_directory_stands_under_the_home_fallback_of_a_refused_temporary_directory_or_ends_in_the_refusal",
    );
    if is_child(id) {
        report(&entered(id));
        let base = || std::fs::canonicalize(Scratch::new().path().parent().unwrap()).unwrap();
        report(&match std::panic::catch_unwind(base) {
            Ok(base) => format!("base {base:?}"),
            Err(refusal) => format!("refused {:?}", refusal.downcast_ref::<String>()),
        });
        return;
    }
    let owner = crate::bind::fixture::euid();
    let own = Scratch::new();
    let temp = own.path().join("refused");
    std::fs::create_dir(&temp).unwrap();
    std::fs::set_permissions(&temp, PermissionsExt::from_mode(0o777)).unwrap();
    let held = std::fs::File::open(&temp).unwrap();
    let pinned = UNIX_EPOCH + Duration::from_secs(86_400);
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let mut home = own.path().join("home");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .unwrap();
    std::fs::set_permissions(&home, PermissionsExt::from_mode(0o700)).unwrap();
    if crate::scratch::select(&temp, Some(&home), owner).is_err() {
        let called = std::env::var_os("HOME").map(PathBuf::from);
        let called = called.filter(|home| home.is_absolute());
        home = called.expect("premise: HOME names an absolute directory");
    }
    crate::scratch::select(&temp, Some(&home), owner)
        .expect("premise: the rule admits the fallback under the home");
    let refusal = crate::scratch::select(&temp, None, owner)
        .expect_err("premise: with no home the selection refuses the directory");
    let fallback = std::fs::canonicalize(home.join(crate::scratch::HOME_BASE)).unwrap();
    let on_disk = crate::bind::fixture::disk_base(fallback.clone());
    assert_eq!(on_disk, fallback, "premise: the fallback is on a disk");

    let refused = ("TMPDIR", temp.as_os_str());
    let chosen = ("HOME", home.as_os_str());
    let homeless = ("HOME", "relative".as_ref());
    for (env, told) in [
        (&[refused, chosen][..], format!("base {fallback:?}")),
        (
            &[refused, homeless],
            format!("refused {:?}", Some(&refusal)),
        ),
    ] {
        let child = ExactChild::spawn(id, env).unwrap();
        let outcome = child.finish(Instant::now() + Duration::from_secs(60));
        let Outcome::Completed { reports } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(reports, [entered(id), told]);
    }
    let entries = std::fs::read_dir(&temp).unwrap().count();
    assert_eq!(entries, 0, "the refused directory's entries");
    // ThreadSanitizer's runtime makes and removes a file of its own below the temporary directory ahead of `main`.
    if !cfg!(kestrike_tsan) {
        let time = held.metadata().unwrap().modified().unwrap();
        assert_eq!(time, pinned, "an entry was made there and removed");
    }
}

/// The simulated rig is its own bench: every stretch runs over it, and `authority` makes each session at the open that takes it, so its draw is empty.
impl<'a> Bench<'a> for Sim<'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

/// A bench over a watched simulated rig that shows the runner's acts on its bench. `admits` answers with the cut `unadmitted` where the bench holds one, and else with `admitted` where it holds one. `held` answers with the bench's `held`. Each draw is noted with the count of opens it was asked for and the rig's place, and is refused with `undrawn` where the bench holds one. Each stretch is noted with the queue its driver is asked for, where the run asked for one. The zeroing's driver states reservation limits, as a volume's does, and the simulated tenures serve with none. `between` is called ahead of the hit stretch, which stands behind the clean stop of a row `hit` and ahead of its warm open.
struct Meddled<'a, 'h> {
    sim: Sim<'a>,
    watch: Watch,
    unadmitted: Option<Cut>,
    admitted: Option<PathBuf>,
    held: Option<PathBuf>,
    undrawn: Option<Cut>,
    draws: Vec<(usize, (usize, usize))>,
    queues: Vec<Option<u32>>,
    between: &'h mut dyn FnMut(&mut Sim<'a>),
}

impl<'a> Bench<'a> for Meddled<'a, '_> {
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        let admitted = self.admitted.clone().unwrap_or_else(|| dir.to_owned());
        self.unadmitted.clone().map_or(Ok(admitted), Err)
    }

    fn held(&mut self) -> Option<PathBuf> {
        self.held.clone()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        if stretch == Stretch::Hit {
            (self.between)(&mut self.sim);
        }
        self.sim.stated = (stretch == Stretch::Zero).then(crate::storage::gate_fixture::limits);
        self.queues.push(self.sim.grant);
        run.stretch(&mut self.sim, stretch)
    }

    fn queue(&mut self, commands: u16) -> u16 {
        let asked = self.sim.grant.replace(commands.into());
        asked.map_or(self.sim.depth, |asked| asked as u16)
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.draws.push((opens, self.watch.place()));
        self.undrawn.clone().map_or(Ok(()), Err)
    }
}

const KEYS: u64 = 48;
const WEIGHTS: [u64; 3] = [2, 1, 2];

/// Three classes, each within one extent: a short record with metadata, a long record of many chunks, and a record with no metadata.
pub(super) fn shape(concurrency: u32) -> Shape {
    let class = |metadata, body| Class { metadata, body };
    Shape {
        bytes: 64 * 1024 * 1024,
        keys: KEYS,
        classes: vec![class(64, 4096), class(256, 200_000), class(0, 9000)],
        concurrency,
        record: None,
        cpus: None,
    }
}

pub(super) fn batch(row: Row, seed: u64, (fills, hits): (u64, u64), concurrency: u32) -> Batch {
    let shape = shape(concurrency);
    let pattern = Pattern::new(seed, fills, shape.classes.clone(), &WEIGHTS).unwrap();
    Batch {
        row,
        pattern,
        hits: Hits::Drawn(hits),
        shape,
        limit_us: u64::MAX,
    }
}

fn ticking() -> impl FnMut() -> Option<u64> {
    let mut now = 0u64;
    move || {
        now += 1;
        Some(now)
    }
}

/// Runs `batch` over a fresh simulated rig in a state directory of its own and returns what the run left with the text it printed.
fn ran(batch: &Batch) -> (Ran, String) {
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &batch.shape);
    let mut out = Vec::new();
    let ran = sent(&mut rig, scratch.path(), batch, ticking(), &mut out);
    (ran, String::from_utf8(out).unwrap())
}

/// The digest on the `WORK` line of a run that ran whole.
fn work_of(row: Row, seed: u64, counts: (u64, u64), concurrency: u32) -> String {
    let (ran, out) = ran(&batch(row, seed, counts, concurrency));
    assert_eq!(ran.cut, None, "{out}");
    let [_, work] = ran.lines.as_slice() else {
        panic!("two lines: {out}");
    };
    work.strip_prefix("WORK ").unwrap().to_owned()
}

/// The digest of the counted rows of `batch` over `keys`, in their order, from the pattern alone: each row adds its key and the length of its record, and a hit the CRC-32C of the pattern's bytes behind them.
fn folded(batch: &Batch, keys: impl IntoIterator<Item = u64>) -> String {
    let crc = Crc32c::detect();
    let mut digest = crc.start();
    for key in keys {
        let class = batch.shape.classes[batch.pattern.class(key)];
        let bytes = content(batch.pattern.seed, key, 1, class.metadata + class.body);
        digest.update(&key.to_le_bytes());
        digest.update(&(bytes.len() as u64).to_le_bytes());
        if batch.row == Row::Hit {
            digest.update(&crc.checksum(&bytes).to_le_bytes());
        }
    }
    format!("{:08x}", digest.finish())
}

/// The digest of `batch` from the pattern alone, by [`folded`]. The hits of a count are the generator's draws on the seed, and the hits of the word `each` the keys below the count of fills in their order.
fn expected(batch: &Batch) -> String {
    let keys: Vec<u64> = match (batch.row, batch.hits) {
        (Row::Fill, _) | (Row::Hit, Hits::Each) => (0..batch.pattern.keys).collect(),
        (Row::Hit, Hits::Drawn(count)) => {
            let mut draws = crate::storage::seeded::SplitMix64::new(batch.pattern.seed);
            (0..count)
                .map(|_| draws.below(batch.pattern.keys))
                .collect()
        }
    };
    folded(batch, keys)
}

/// Over the fixture's three classes of other record lengths, the digest is the pattern's for the seed, the row and the counts, so it is equal across two runs and across concurrency 1 and 8, and it differs for a second seed, for another count and for the other row.
#[test]
fn the_work_line_follows_the_seed_the_row_and_the_counts_and_no_completion_order() {
    for (row, counts) in [(Row::Fill, (40, 96)), (Row::Hit, (24, 96))] {
        let first = work_of(row, 7, counts, 8);
        assert_eq!(first, expected(&batch(row, 7, counts, 8)), "{row:?}");
        assert_eq!(work_of(row, 7, counts, 8), first, "{row:?}: a second run");
        assert_eq!(work_of(row, 7, counts, 1), first, "{row:?}: concurrency 1");
        assert_ne!(work_of(row, 8, counts, 8), first, "{row:?}: a second seed");
    }
    let fewer = [
        (Row::Fill, (39, 96), (40, 96)),
        (Row::Hit, (24, 95), (24, 96)),
    ];
    for (row, less, more) in fewer {
        assert_ne!(
            work_of(row, 7, less, 8),
            work_of(row, 7, more, 8),
            "{row:?}"
        );
    }
    let (fill, hit) = (
        work_of(Row::Fill, 7, (24, 24), 8),
        work_of(Row::Hit, 7, (24, 24), 8),
    );
    assert_ne!(fill, hit, "one pair of counts under each row");
}

/// `WORK` holds eight digits where the digest's first digit is 0. The case takes the first seed whose row of fills has such a digest by the pattern alone, and the run of that seed prints the digest whole.
#[test]
fn a_work_digest_whose_first_digit_is_0_is_printed_in_eight_digits() {
    let counts = (8, 8);
    let low = (0..4096u64)
        .map(|seed| (seed, expected(&batch(Row::Fill, seed, counts, 8))))
        .find(|(_, digest)| digest.starts_with('0'));
    let (seed, digest) = low.expect("a seed whose digest starts with 0");
    assert_eq!(digest.len(), 8, "{digest}");
    assert_eq!(work_of(Row::Fill, seed, counts, 8), digest, "seed {seed}");
}

/// The rows of a batch are a function of the seed and the counts: the fills are the keys in order, and the hits are the keys that `SplitMix64` on the seed draws below the count of fills, each at version 1 in the pattern's class of its key.
#[test]
fn the_fills_are_the_keys_in_order_and_the_hits_are_the_seed_s_draws_of_filled_keys() {
    let batch = batch(Row::Hit, 11, (24, 500), 8);
    let filled = fills(&batch.pattern, batch.pattern.keys).unwrap();
    let read = hits(&batch.pattern, batch.pattern.keys, batch.hits).unwrap();
    let mut draws = crate::storage::seeded::SplitMix64::new(11);
    let drawn: Vec<u64> = (0..500).map(|_| draws.below(24)).collect();
    for (rows, op, keys) in [
        (&filled, Op::Fill, (0..24).collect::<Vec<u64>>()),
        (&read, Op::Get, drawn),
    ] {
        let asked = keys.iter().map(|&key| Request {
            op,
            key,
            version: 1,
            class: batch.pattern.class(key),
        });
        let made = rows.iter().map(|row| (row.offset_us, row.request));
        assert!(made.eq(asked.map(|request| (None, request))), "{op:?}");
    }
}

/// The first 24 draws of seed 0 below 24 fills, worked out apart from this crate's generator: the outputs of the reference `splitmix64.c` from the state 0 (Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014), each reduced modulo 24. The state advances by 0x9E3779B97F4A7C15 a draw, and an output is the advanced state `z` through `z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9`, `z = (z ^ (z >> 27)) * 0x94D049BB133111EB` and `z ^ (z >> 31)`, in 64-bit arithmetic. The first three outputs are 0xE220A8397B1DCDAF, 0x6E789E6AA1B965F4 and 0x06C45D188009454F, whose remainders by 24 are 7, 12 and 7. The 24 draws name 14 keys and leave ten read by none: 0, 2, 5, 6, 8, 9, 10, 13, 16 and 23.
const DRAWS: [u64; 24] = [
    7, 12, 7, 4, 19, 18, 17, 20, 11, 14, 1, 22, 3, 15, 17, 19, 21, 14, 12, 4, 15, 21, 18, 4,
];

/// With a count the hits are the seed's draws, in their order: the gets of 24 hits of 24 fills at seed 0 are the keys of [`DRAWS`], and those of 5 hits their first five. A run of the 24 hits over the simulated rig prints the count as given and the digest of those keys in that order from the pattern alone. So a count that draws other keys, the same keys in another order, or another count of them fails here, whatever this crate's generator gives.
#[test]
fn the_hits_of_a_count_at_seed_0_are_the_reference_generator_s_draws_in_their_order() {
    let batch = batch(Row::Hit, 0, (24, 24), 8);
    let keys = |count: u64| -> Vec<u64> {
        let rows = hits(&batch.pattern, batch.pattern.keys, Hits::Drawn(count)).unwrap();
        rows.iter().map(|row| row.request.key).collect()
    };
    assert_eq!(keys(24), DRAWS);
    assert_eq!(keys(5), DRAWS[..5]);
    let (ran, out) = ran(&batch);
    assert_eq!(ran.cut, None, "{out}");
    let stated = "BATCH {\"row\": \"hit\", \"seed\": 0, \"count\": 24, \"concurrency\": 8}";
    let work = format!("WORK {}", folded(&batch, DRAWS));
    assert_eq!(ran.lines, [stated.to_owned(), work], "{out}");
}

/// A batch of row `hit` over `fills` fills whose hits are the word `each`.
fn each(seed: u64, fills: u64, concurrency: u32) -> Batch {
    Batch {
        hits: Hits::Each,
        ..batch(Row::Hit, seed, (fills, 0), concurrency)
    }
}

/// With the word `each` a row `hit` sends one get of each filled key, in key order from 0 up, and no other. At two seeds, the case takes 24 and 45 fills, which are no powers of two, one fill, and the two counts at the boundary of the pattern's largest class: the count that ends directly below the first key above 0 that the seed's pattern gives that class, and the count that ends on that key. For each, the batch counts its fills as its hits, and its rows are the gets of the keys below the count of fills in their order, each once, at version 1 in the pattern's class of its key. A run over the simulated rig is whole, its `BATCH` line states the count of the fills as its count, and its `WORK` line holds the digest of those keys in that order from the pattern alone, at concurrency 8 and, for one of them, at 1. So a run that still draws fails at its rows and at its digest, a run that reads one key fewer at its count, and a run that reads one key more sends a get of a key that was not filled.
#[test]
fn a_row_hit_with_the_word_each_reads_each_filled_key_once_in_key_order() {
    for seed in [7, 11] {
        let pattern = each(seed, KEYS, 8).pattern;
        let large = (1..KEYS).find(|&key| pattern.class(key) == 1);
        let large = large.expect("premise: a key above 0 of the largest class");
        for fills in [24, 45, 1, large, large + 1] {
            let batch = each(seed, fills, 8);
            let counted = (batch.hits(), batch.count());
            assert_eq!(counted, (fills, fills), "seed {seed}: {fills} fills");
            let rows = hits(&batch.pattern, batch.pattern.keys, batch.hits).unwrap();
            let asked = (0..fills).map(|key| Request {
                op: Op::Get,
                key,
                version: 1,
                class: batch.pattern.class(key),
            });
            let made = rows.iter().map(|row| (row.offset_us, row.request));
            assert!(
                made.eq(asked.map(|request| (None, request))),
                "seed {seed}: {fills} fills"
            );
            let (ran, out) = ran(&batch);
            assert_eq!(ran.cut, None, "seed {seed}: {fills} fills: {out}");
            let stated = format!(
                "BATCH {{\"row\": \"hit\", \"seed\": {seed}, \"count\": {fills}, \"concurrency\": 8}}"
            );
            let work = format!("WORK {}", folded(&batch, 0..fills));
            assert_eq!(ran.lines, [stated, work], "seed {seed}: {fills} fills");
        }
    }
    let alone = each(7, 24, 1);
    let (ran, out) = ran(&alone);
    assert_eq!(ran.cut, None, "{out}");
    let stated = "BATCH {\"row\": \"hit\", \"seed\": 7, \"count\": 24, \"concurrency\": 1}";
    let work = format!("WORK {}", folded(&alone, 0..24));
    assert_eq!(ran.lines, [stated.to_owned(), work], "{out}");
}

/// One driver of a watched rig: the commands it accepted, in order, each by its operation and device range.
type Session = Vec<(Operation, DeviceRange)>;

fn accepted(control: &SimControl) -> Session {
    let capture = control.capture();
    assert!(!capture.overflow, "the capture holds every command");
    let commands = capture.events.iter().filter_map(|event| match event {
        Captured::Submitted {
            operation, device, ..
        } => Some((*operation, *device)),
        Captured::Delivered { .. } => None,
    });
    commands.collect()
}

/// The count of the commands a driver holds accepted and undelivered behind each event of its capture.
fn in_flight(control: &SimControl) -> impl Iterator<Item = usize> {
    let mut held = 0usize;
    let events = control.capture().events.into_iter();
    events.map(move |event| {
        held = match event {
            Captured::Submitted { .. } => held + 1,
            Captured::Delivered { .. } => held.saturating_sub(1),
        };
        held
    })
}

/// The sessions of the drivers a rig has taken back, in order, with each one's captured events, and the control of the driver that stands.
#[derive(Clone, Default)]
struct Watch {
    live: Rc<RefCell<Option<SimControl>>>,
    ended: Rc<RefCell<Vec<Session>>>,
    captures: Rc<RefCell<Vec<Vec<Captured>>>>,
}

impl Watch {
    fn over(rig: &mut Sim<'_>) -> Self {
        let watch = Self::default();
        let seen = watch.clone();
        rig.watch = Some(Box::new(move |control| {
            let ended = seen.live.replace(control.cloned());
            let session = ended.as_ref().map(accepted);
            seen.ended.borrow_mut().extend(session);
            let events = ended.as_ref().map(|control| control.capture().events);
            seen.captures.borrow_mut().extend(events);
        }));
        watch
    }

    /// The count of the drivers that ended and of the commands the standing driver has accepted.
    fn place(&self) -> (usize, usize) {
        let commands = (self.live.borrow().as_ref()).map_or(0, |control| accepted(control).len());
        (self.ended.borrow().len(), commands)
    }

    /// The count of the commands the standing driver holds accepted and undelivered.
    fn undelivered(&self) -> usize {
        let live = self.live.borrow();
        let last = live.as_ref().and_then(|control| in_flight(control).last());
        last.unwrap_or(0)
    }
}

/// An output that notes, at each line it takes and at each flush, where the watched rig stands, at each line how many commands the standing driver holds undelivered, and at each flush how many lines it has taken by then.
struct Marked<'w> {
    watch: &'w Watch,
    text: Vec<u8>,
    places: Vec<(usize, usize)>,
    undelivered: Vec<usize>,
    flushed: Vec<(usize, (usize, usize))>,
}

impl Write for Marked<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.places.push(self.watch.place());
        self.undelivered.push(self.watch.undelivered());
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushed.push((self.places.len(), self.watch.place()));
        Ok(())
    }
}

/// What a watched run leaves: the run, the text it printed, the rig's place at each printed line and at each flush, the commands undelivered at each line, the sessions of its drivers with each one's captured events, each draw's count of opens with the rig's place at the draw, and each stretch's queue.
struct Watched {
    ran: Ran,
    text: String,
    places: Vec<(usize, usize)>,
    undelivered: Vec<usize>,
    flushed: Vec<(usize, (usize, usize))>,
    sessions: Vec<Session>,
    captures: Vec<Vec<Captured>>,
    draws: Vec<(usize, (usize, usize))>,
    queues: Vec<Option<u32>>,
}

/// What a watched run's bench and rig do beside carrying the stretches: the cut or the directory the bench admits in place of the run's, the path it holds, the cut of its draw, the count of the driver stop that the rig refuses, the hook ahead of the hit stretch, the medium in place of a bare one, and the hook at each reading of the run's clock while a driver stands. That last hook is called with the count of the drivers that ended and the standing driver's control. The run reads its clock ahead of each turn of the device, so the hook finds a command between its acceptance and its execution.
#[derive(Default)]
struct Acts<'h> {
    unadmitted: Option<Cut>,
    admitted: Option<PathBuf>,
    held: Option<PathBuf>,
    undrawn: Option<Cut>,
    unstopped: Option<u32>,
    between: Option<&'h mut dyn FnMut(&mut Sim<'_>)>,
    medium: Option<Media>,
    turned: Option<Turned<'h>>,
}

type Turned<'h> = &'h mut dyn FnMut(usize, &SimControl);

fn watched(batch: &Batch, dir: &Path, between: &mut dyn FnMut(&mut Sim<'_>)) -> Watched {
    let acts = Acts {
        between: Some(between),
        ..Acts::default()
    };
    acted(batch, dir, acts)
}

fn acted(batch: &Batch, dir: &Path, mut acts: Acts<'_>) -> Watched {
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &batch.shape);
    sim.media = acts.medium.unwrap_or(sim.media);
    sim.stop_refused_at = acts.unstopped;
    let watch = Watch::over(&mut sim);
    let mut out = Marked {
        watch: &watch,
        text: Vec::new(),
        places: Vec::new(),
        undelivered: Vec::new(),
        flushed: Vec::new(),
    };
    let mut none = |_: &mut Sim<'_>| {};
    let mut rig = Meddled {
        sim,
        watch: watch.clone(),
        unadmitted: acts.unadmitted,
        admitted: acts.admitted,
        held: acts.held,
        undrawn: acts.undrawn,
        draws: Vec::new(),
        queues: Vec::new(),
        between: acts.between.unwrap_or(&mut none),
    };
    let mut tick = ticking();
    let clock = || {
        if let (Some(turned), Some(control)) = (&mut acts.turned, &*watch.live.borrow()) {
            turned(watch.ended.borrow().len(), control);
        }
        tick()
    };
    let ran = sent(&mut rig, dir, batch, clock, &mut out);
    assert!(!rig.sim.attached(), "the run left a driver standing");
    Watched {
        ran,
        text: String::from_utf8(out.text).unwrap(),
        places: out.places,
        undelivered: out.undelivered,
        flushed: out.flushed,
        sessions: watch.ended.take(),
        captures: watch.captures.take(),
        draws: rig.draws,
        queues: rig.queues,
    }
}

/// `BATCH` stands ahead of the first counted request and `WORK` behind the last: at `BATCH` the tenure's driver has accepted the open's commands alone, each inside the metadata prefix; every command on the payload between the two lines is of the row's operation, at least one for each counted request; at `WORK` the driver has delivered every command it accepted, and behind `WORK` it accepts none. Each line is flushed where it is written, ahead of the driver's next command. Both lines stand in the run's last tenure, so the fills ahead of a row `hit`'s gets end ahead of `BATCH`. The case reads the commands the driver accepted and delivered: a get submits its first read at its start, and a fill its first write once the loop settles it, so for row `fill` the case places `BATCH` ahead of the first write and not ahead of the bodies the loop builds before it.
#[test]
fn batch_stands_ahead_of_the_first_counted_request_and_work_behind_the_last() {
    for (row, tenures, moves) in [
        (Row::Fill, 2, Operation::Write),
        (Row::Hit, 3, Operation::Read),
    ] {
        let batch = batch(row, 7, (24, 64), 8);
        let prefix = batch.shape.prefix().unwrap();
        let scratch = Scratch::new();
        let Watched {
            ran,
            text,
            places,
            undelivered,
            flushed,
            sessions,
            ..
        } = watched(&batch, scratch.path(), &mut |_| {});
        assert_eq!(ran.cut, None, "{row:?}");
        let count = batch.count();
        let word = row.word();
        let first = format!(
            "BATCH {{\"row\": \"{word}\", \"seed\": 7, \"count\": {count}, \"concurrency\": 8}}"
        );
        assert_eq!(ran.lines[0], first);
        assert_eq!(text, format!("\n{first}\n\n{}\n", ran.lines[1]), "{row:?}");
        let digest = ran.lines[1].strip_prefix("WORK ").unwrap();
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        assert!(digest.len() == 8 && digest.bytes().all(hex), "{digest}");
        assert_eq!(
            sessions.len(),
            tenures,
            "{row:?}: a zeroing and the tenures"
        );
        let last = sessions.len() - 1;
        let [(at_batch, ahead), (at_work, behind)] = places[..] else {
            panic!("{row:?}: two printed lines: {places:?}");
        };
        assert_eq!((at_batch, at_work), (last, last), "{row:?}");
        let behind_its_line = [(1, places[0]), (2, places[1])];
        assert_eq!(
            flushed, behind_its_line,
            "{row:?}: each line is flushed in place, behind its own write"
        );
        assert_eq!(undelivered[1], 0, "{row:?}: every command ended at WORK");
        let session = &sessions[last];
        let inside = |(_, range): &(Operation, DeviceRange)| range.end() <= prefix;
        assert!(ahead > 0 && session[..ahead].iter().all(inside), "{row:?}");
        let counted = session[ahead..behind].iter();
        let payload: Vec<Operation> = counted
            .filter(|command| !inside(command))
            .map(|(operation, _)| *operation)
            .collect();
        assert!(payload.len() as u64 >= count, "{row:?}: {}", payload.len());
        assert!(
            payload.iter().all(|operation| *operation == moves),
            "{row:?}"
        );
        assert_eq!(
            session.len(),
            behind,
            "{row:?}: the stop submits no command"
        );
    }
}

/// One workload at two shapes. The fixture workload goes through `given` once with no shape record and once with the record of the `ebs` members, and each batch runs whole over the simulated rig, for row `fill` and for row `hit`. Ahead of a run the case clears the shape's CPUs, which keeps the fixture's CPUs 3 and 7 out of it: a plan with no pair reads the thread's permitted CPUs. It lifts the limit as well, so the reading of the clock that `given` took enters no run. The seed draws the class of 200,000 bytes for at least one key. With no record, the longest command on the payload between the two lines holds at most the default's buffer of 16,384 bytes; with the `ebs` record it holds more than that and at most that record's buffer of 262,144 bytes. The record's line of each run then states the shape the run was given: the six values of the harness's default at the workload's concurrency of 2, with no digest, and the members of the `ebs` file with the SHA-256 of its bytes. A batch that records a requested shape and runs the default fails at the second run's commands, and one that runs it and records nothing fails at its line.
#[test]
fn one_workload_at_two_shapes_sends_two_command_geometries_and_states_each_in_its_record() {
    let default = serde_json::json!({
        "read_ops": 2,
        "read_commands": 4,
        "read_ahead": 0,
        "buffer_bytes": 16384,
        "table_depth": 8,
        "metadata_commands": 1,
    });
    let ebs = serde_json::json!({
        "read_ops": 8,
        "read_commands": 8,
        "read_ahead": 0,
        "buffer_bytes": 262144,
        "table_depth": 16,
        "metadata_commands": 1,
        "sha256": EBS_SHA256,
    });
    for row in [Row::Fill, Row::Hit] {
        let inputs = || Inputs::new("ebs").with("ROW", row.word());
        let mut stated = Vec::new();
        for (inputs, longest) in [
            (inputs(), 1..=16_384u32),
            (inputs().shaped(EBS), 16_385..=262_144),
        ] {
            let mut read = given(&inputs.var(), pair()).unwrap_or_else(|why| panic!("{why}"));
            (read.batch.shape.cpus, read.batch.limit_us) = (None, u64::MAX);
            let pattern = &read.batch.pattern;
            let large = (0..pattern.keys).any(|key| pattern.class(key) == 1);
            assert!(large, "premise: a key of the class of 200,000 bytes");
            let prefix = read.batch.shape.prefix().unwrap();
            let scratch = Scratch::new();
            let Watched {
                ran,
                places,
                sessions,
                ..
            } = acted(&read.batch, scratch.path(), Acts::default());
            assert_eq!(ran.cut, None, "{row:?}: {longest:?}");
            let [(_, ahead), (_, behind)] = places[..] else {
                panic!("{row:?}: two printed lines: {places:?}");
            };
            let session = sessions.last().expect("the tenure of the counted work");
            let payload = session[ahead..behind]
                .iter()
                .filter(|(_, range)| range.end() > prefix);
            let most = payload.map(|(_, range)| range.byte_len()).max();
            assert!(
                most.is_some_and(|most| longest.contains(&most)),
                "{row:?}: the longest command on the payload holds {most:?} bytes, outside {longest:?}"
            );
            let [batch, work] = &ran.lines[..] else {
                panic!("{row:?}: two lines: {:?}", ran.lines);
            };
            let open = ran
                .opens
                .last()
                .expect("the open ahead of the counted work");
            let line = record::line(&read, open, (batch, work), false);
            let record: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
            stated.push(record["shape"].clone());
        }
        assert_eq!(stated, [default.clone(), ebs.clone()], "{row:?}");
    }
}

/// The tape of a standing run whose load is `batch`'s fills: each key in the pattern's class under the batch's seed, with one open row and the saturation's rows of filled keys.
fn tape_of(batch: &Batch) -> Tape {
    let class = |key: u64| batch.pattern.class(key);
    let (seed, keys, digest) = (batch.pattern.seed, batch.pattern.keys, "0".repeat(64));
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"made\",\"seed\":{seed},\"workload_sha256\":\"{digest}\"}}\n"
    );
    text += &format!("{{\"section\":\"load\",\"rows\":{keys}}}\n");
    for key in 0..keys {
        text += &format!("[null,\"fill\",{key},{},1]\n", class(key));
    }
    text += "{\"section\":\"open\",\"rows\":1,\"rate\":1}\n";
    text += &format!("[0,\"get\",0,{},1]\n", class(0));
    text += &format!("{{\"section\":\"saturation\",\"rows\":{keys}}}\n");
    for key in 0..keys {
        text += &format!("[null,\"get\",{key},{},1]\n", class(key));
    }
    Tape::parse(&text).unwrap()
}

/// What the first tenure of a run leaves: the sessions of its zeroing and of its tenure, its open record, and the serial, the session and the checkpoint of the owner file behind its clean stop. These are what two runs of one load share: the owner file's nonce and the medium's bytes hold draws of each run's own.
#[derive(Debug, PartialEq)]
struct FirstTenure {
    zeroing: Session,
    tenure: Session,
    open: OpenRecord,
    owner: (String, u64, crate::storage::warm_cycle::Captured),
}

fn owner_of(dir: &Path) -> (String, u64, crate::storage::warm_cycle::Captured) {
    let line = state::read(dir, state::OWNER)
        .unwrap()
        .expect("an owner file");
    let file = OwnerFile::parse(&line).expect("a canonical owner file");
    (file.serial, file.session, file.captured)
}

/// The first tenure of the cell's five-phase run under `batch`'s load: the zeroing, the cold open, the load in the closed mode, a steady and a saturation span of no request, and the clean stop. The clock stops reading once that tenure's driver has ended, which cuts the run ahead of its restart.
fn standing(batch: &Batch, dir: &Path) -> FirstTenure {
    let plan = Plan {
        shape: batch.shape.clone(),
        run: "made".to_owned(),
        population: batch.pattern.keys,
        rate: 1,
        steady_s: 0,
        saturation_s: 0,
        restart_span_s: 1,
        refill_cap_s: 1,
        limit_us: u64::MAX,
        samples_limit: FILE_LIMIT,
        fills: None,
        full: false,
    };
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &batch.shape);
    let watch = Watch::over(&mut rig);
    let (ended, mut now) = (watch.ended.clone(), 0u64);
    let clock = move || {
        now += 1;
        (ended.borrow().len() < 2).then_some(now)
    };
    let mut ran = five_phases(&mut rig, dir, &plan, &tape_of(batch), clock);
    assert_eq!(
        ran.cut,
        Some(Cut::new("clock")),
        "cut behind the first tenure"
    );
    let [zeroing, tenure] = <[Session; 2]>::try_from(watch.ended.take()).expect("two drivers");
    FirstTenure {
        zeroing,
        tenure,
        open: ran.opens.remove(0),
        owner: owner_of(dir),
    }
}

/// The device acts of a run ahead of its first counted request are those of the standing measure, the cell's five-phase run. Under one load, a row `hit`'s zeroing, cold open, fills and clean stop are, command for command, those of the five-phase run through its first tenure, with the same open record and, in the owner file behind the clean stop, the same serial, session and checkpoint; the file's nonce is each run's own draw. A row `fill`'s zeroing and open record are the same, and its tenure is the standing tenure's commands up to the end of the load, whole: behind `WORK` its stop submits none, and the commands the standing tenure holds behind them, the clean stop's, hold none on the payload, so no command of the load is missing. The custody mark of a tenure is written by the cell's `custody_begun` in the state directory of a bound volume, outside any rig, so over the simulated rig the case compares the commands, the open record and the owner file.
#[test]
fn the_device_acts_of_a_run_are_those_of_the_standing_measure_s_first_tenure() {
    let hit = batch(Row::Hit, 7, (24, 64), 8);
    let dirs = [Scratch::new(), Scratch::new(), Scratch::new()];
    let standing = standing(&hit, dirs[0].path());
    assert_eq!(standing.open.open, Opened::Cold);
    assert!(!standing.zeroing.is_empty() && !standing.tenure.is_empty());

    let (dir, mut owner) = (dirs[1].path(), None);
    let mut ran = watched(&hit, dir, &mut |_| owner = Some(owner_of(dir)));
    assert_eq!(ran.ran.cut, None);
    let mut sessions = ran.sessions.into_iter();
    let first = FirstTenure {
        zeroing: sessions.next().unwrap(),
        tenure: sessions.next().unwrap(),
        open: ran.ran.opens.remove(0),
        owner: owner.expect("the hook behind the clean stop"),
    };
    assert_eq!(first.zeroing, standing.zeroing, "the zeroing");
    assert_eq!(
        first.tenure, standing.tenure,
        "the open, the load and the clean stop"
    );
    assert_eq!(first.open, standing.open, "the open record");
    assert_eq!(
        first.owner, standing.owner,
        "the owner file's serial, session and checkpoint"
    );

    let fill = batch(Row::Fill, 7, (24, 64), 8);
    let ran = watched(&fill, dirs[2].path(), &mut |_| {});
    assert_eq!(ran.ran.cut, None);
    let [zeroing, tenure] = <[Session; 2]>::try_from(ran.sessions).expect("two drivers");
    assert_eq!(zeroing, standing.zeroing, "row fill: the zeroing");
    assert_eq!(ran.ran.opens, [standing.open], "row fill: the open record");
    let [(_, ahead), (_, behind)] = ran.places[..] else {
        panic!("two printed lines: {:?}", ran.places);
    };
    assert!(0 < ahead && ahead < behind && behind == tenure.len());
    assert!(
        standing.tenure.starts_with(&tenure),
        "row fill: the open and the load"
    );
    let prefix = fill.shape.prefix().unwrap();
    let rest = &standing.tenure[tenure.len()..];
    assert!(!rest.is_empty(), "the clean stop's commands");
    assert!(
        rest.iter().all(|(_, range)| range.end() <= prefix),
        "row fill: the whole load: the standing tenure holds no payload command behind it"
    );
}

/// The bench's acts stand where the cell's store-backed bench asks for them. The runner zeroes and opens in the directory the bench admits, in place of the one it was handed, and draws once, directly behind the zeroing and ahead of the first open: the sessions of one open for row `fill` and of two for row `hit`. That draw is the run's last: the warm open of row `hit` takes a session above the one the owner file names.
#[test]
fn the_runner_draws_once_behind_the_zeroing_and_works_in_the_admitted_directory() {
    for (row, opens) in [(Row::Fill, 1), (Row::Hit, 2)] {
        let batch = batch(row, 7, (24, 64), 8);
        let scratch = Scratch::new();
        let (admitted, spelled) = (scratch.path(), scratch.path().join("spelled"));
        let mut owner = None;
        let mut between = |_: &mut Sim<'_>| owner = Some(owner_of(admitted));
        let acts = Acts {
            admitted: Some(admitted.to_owned()),
            between: Some(&mut between),
            ..Acts::default()
        };
        let ran = acted(&batch, &spelled, acts);
        assert_eq!(ran.ran.cut, None, "{row:?}");
        assert_eq!(
            ran.draws,
            [(opens, (1, 0))],
            "{row:?}: one draw behind the zeroing"
        );
        assert!(!spelled.exists(), "{row:?}: the handed directory");
        let sessions: Vec<u64> = (ran.ran.opens.iter())
            .map(|open| open.session.expect("a session"))
            .collect();
        match (row, owner) {
            (Row::Fill, None) => assert_eq!(sessions.len(), 1),
            (Row::Hit, Some((_, kept, _))) => {
                assert_eq!(sessions[0], kept, "the owner file names the cold open's");
                assert!(sessions[1] > kept, "the warm open's session: {sessions:?}");
                assert_eq!(ran.ran.opens[1].open, Opened::Warm);
            }
            (row, owner) => panic!("{row:?}: {owner:?}"),
        }
    }
}

/// The zeroing runs through the path the bench holds, and in the admitted directory where the bench holds none. The bench admits one private directory and holds a link to another, each furnished as a cell's: `zero_held` follows the held link, so the zeroing runs to its end in the directory the link leads to, whose owner file and soak store it removes, the draw behind it is asked, and the admitted directory keeps every entry. A zeroing given the admitted directory in the held path's place would leave the held directory as it stood and empty the admitted one. With no path held, the bench admits the link itself, which the owner's `zero` refuses ahead of any driver.
#[test]
fn the_zeroing_runs_through_the_path_the_bench_holds() {
    let batch = batch(Row::Fill, 7, (24, 8), 8);
    let (admitted, held, links) = (Scratch::new(), Scratch::new(), Scratch::new());
    furnished(admitted.path(), "the admitted cell");
    furnished(held.path(), "the held cell");
    let link = links.path().join("state");
    std::os::unix::fs::symlink(held.path(), &link).unwrap();
    let drawn = Cut::new("the draw ends the run");
    let acts = |admits: &Path, held: Option<&Path>| Acts {
        admitted: Some(admits.to_owned()),
        held: held.map(Path::to_owned),
        undrawn: Some(drawn.clone()),
        ..Acts::default()
    };
    let stood = entries(admitted.path());
    let furnishings = [state::OWNER, crate::soak::STORE_DIR];
    assert_eq!(names(held.path()), furnishings, "premise: as furnished");
    let through = acted(&batch, admitted.path(), acts(admitted.path(), Some(&link)));
    assert_eq!(through.ran.cut, Some(drawn.clone()));
    assert_eq!(through.draws, [(1, (1, 0))], "the zeroing ran to its end");
    assert_eq!(entries(admitted.path()), stood, "the admitted directory");
    let left = names(held.path());
    assert!(left.is_empty(), "the held directory is zeroed: {left:?}");
    let named = acted(&batch, admitted.path(), acts(&link, None));
    let refused = Cut::new("the state directory is no private directory");
    assert_eq!(named.ran.cut, Some(refused));
    assert!(named.sessions.is_empty() && named.draws.is_empty());
    assert_eq!(entries(admitted.path()), stood, "the admitted directory");
}

/// The held form's last component is the directory itself. A link to a private directory stands in for the path of a descriptor: the owner's check of a state directory's entry refuses the link and takes the link's held form, which resolves to the directory the link names.
#[test]
fn the_held_form_of_a_link_reads_as_the_directory_it_leads_to() {
    let (scratch, links) = (Scratch::new(), Scratch::new());
    let link = links.path().join("state");
    std::os::unix::fs::symlink(scratch.path(), &link).unwrap();
    let form = held_form(&link);
    let entry = |path: &Path| std::fs::symlink_metadata(path).unwrap().file_type();
    assert!(
        entry(&link).is_symlink(),
        "premise: the held path is a link"
    );
    assert!(entry(&form).is_dir(), "{form:?}");
    let resolved = |path: &Path| std::fs::canonicalize(path).unwrap();
    assert_eq!(resolved(&form), resolved(scratch.path()));
    let refused = Cut::new("the state directory is no private directory");
    assert_eq!(admit_store(&link), Err(refused), "the link itself");
    assert_eq!(admit_store(&form), Ok(()), "the held form");
}

/// A directory the bench refuses cuts the run ahead of the zeroing: no driver starts, no draw is asked and no line is printed.
#[test]
fn a_directory_the_bench_refuses_cuts_the_run_ahead_of_the_zeroing() {
    let batch = batch(Row::Hit, 7, (24, 64), 8);
    let scratch = Scratch::new();
    let refused = Cut::new("the session store stands in another directory");
    let acts = Acts {
        unadmitted: Some(refused.clone()),
        ..Acts::default()
    };
    let ran = acted(&batch, scratch.path(), acts);
    assert_eq!(ran.ran.cut, Some(refused));
    assert!(ran.sessions.is_empty() && ran.draws.is_empty());
    assert!(ran.ran.opens.is_empty() && ran.text.is_empty());
}

/// A draw that returns a cut ends the run ahead of the fills: behind the zeroing the run starts no driver, makes no open and prints no line, and that draw is the one the bench is asked for.
#[test]
fn a_draw_that_is_refused_cuts_the_run_ahead_of_the_fills() {
    for (row, opens) in [(Row::Fill, 1), (Row::Hit, 2)] {
        let batch = batch(row, 7, (24, 64), 8);
        let scratch = Scratch::new();
        let refused = Cut::new("the soak store refuses a session");
        let acts = Acts {
            undrawn: Some(refused.clone()),
            ..Acts::default()
        };
        let ran = acted(&batch, scratch.path(), acts);
        assert_eq!(ran.ran.cut, Some(refused), "{row:?}");
        assert_eq!(ran.draws, [(opens, (1, 0))], "{row:?}");
        assert_eq!(ran.sessions.len(), 1, "{row:?}: the zeroing's driver alone");
        assert!(ran.ran.opens.is_empty() && ran.ran.lines.is_empty());
        assert!(ran.text.is_empty(), "{row:?}: {}", ran.text);
    }
}

/// An output that calls `at` with each line it takes and keeps the line where `at` takes it. A line that `at` refuses is refused to the writer.
struct Hooked<F: FnMut(&[u8]) -> std::io::Result<()>> {
    text: Vec<u8>,
    at: F,
}

impl<F: FnMut(&[u8]) -> std::io::Result<()>> Write for Hooked<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        (self.at)(bytes)?;
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A fill that is not acknowledged fails the run. A volume with room for a few records refuses a fill of the batch, and the run is cut at that fill with `BATCH` printed and no `WORK`. For row `hit` the fills stand ahead of the counted gets: the same refusal cuts the run at that fill with no line printed and no warm open, so no get is sent behind fills that were cut.
#[test]
fn a_fill_that_is_not_acknowledged_cuts_the_run_with_no_work_line() {
    let ran_over = ran;
    let mut small = batch(Row::Fill, 7, (40, 8), 8);
    small.shape.bytes = small.shape.prefix().unwrap() + (512 << 10);
    let (ran, out) = ran(&small);
    let cut = ran.cut.expect("a cut").what;
    assert!(
        cut.starts_with("fill: fill of key ") && cut.ends_with(" refused"),
        "{cut}"
    );
    assert_eq!(ran.lines.len(), 1, "{out}");
    assert!(
        out.starts_with("\nBATCH ") && !out.contains("WORK"),
        "{out}"
    );
    let mut small = batch(Row::Hit, 7, (40, 8), 8);
    small.shape.bytes = small.shape.prefix().unwrap() + (512 << 10);
    assert!(matches!(small.shape.guard(), Ok(Some(_))), "a warm guard");
    let (ran, out) = ran_over(&small);
    let cut = ran.cut.expect("a cut").what;
    assert!(
        cut.starts_with("fill: fill of key ") && cut.ends_with(" refused"),
        "row hit: {cut}"
    );
    assert!(ran.lines.is_empty() && out.is_empty(), "row hit: {out}");
    assert_eq!(ran.opens.len(), 1, "row hit: the cold open alone");
}

/// A get that is no hit fails the run. The payload's bytes are flipped as `BATCH` is printed, behind the warm open, so the counted gets fail, and the first get that ends in error cuts the run with its tenure stopped, `BATCH` printed and no `WORK`. The comparison of a hit's bytes with the pattern is the cell's operations' own, which this module calls; their cases hold it.
#[test]
fn a_get_that_is_no_hit_cuts_the_run_with_no_work_line() {
    let batch = batch(Row::Hit, 7, (24, 64), 8);
    let prefix = usize::try_from(batch.shape.prefix().unwrap()).unwrap();
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &batch.shape);
    let media: Media = rig.media.clone();
    let mut spoiled = false;
    let mut out = Hooked {
        text: Vec::new(),
        at: |_: &[u8]| {
            if !std::mem::replace(&mut spoiled, true) {
                let mut bytes = media.borrow_mut();
                bytes[prefix..].iter_mut().for_each(|byte| *byte = !*byte);
            }
            Ok(())
        },
    };
    let ran = sent(&mut rig, scratch.path(), &batch, ticking(), &mut out);
    assert!(!rig.attached(), "the cut tenure is stopped");
    let cut = ran.cut.expect("a cut").what;
    assert!(
        cut.starts_with("hit: get of key ") && cut.ends_with(" error"),
        "{cut}"
    );
    let words: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(words, [Opened::Cold, Opened::Warm]);
    let text = String::from_utf8(out.text).unwrap();
    assert_eq!(ran.lines.len(), 1, "{text}");
    assert!(
        text.starts_with("\nBATCH ") && !text.contains("WORK"),
        "{text}"
    );
}

/// A hit that ends with no sum fails the run in words that name its cause. Ahead of the hit stretch the case removes the owner file, and a cold tenure of its own fills key 0, the one filled key, at version 2 and ends with a clean stop, so the device holds another version than the row's gets ask. The first counted get ends hit by the cell's operations, whose comparison goes by the read's own version, and its read left no sum at version 1: the runner cuts the run there with the get's key and that cause, where the loop's own cut reads an error alone, with the tenure stopped, `BATCH` printed and no `WORK`. The same run with no such tenure is whole.
#[test]
fn a_hit_that_ends_with_no_sum_cuts_the_run_in_words_that_name_its_cause() {
    let batch = batch(Row::Hit, 7, (1, 4), 1);
    let classes = batch.shape.classes.as_slice();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut newer = |sim: &mut Sim<'_>| {
        std::fs::remove_file(dir.join(state::OWNER)).unwrap();
        let storages = Storages::default();
        let mut admit = || Ok(());
        let (record, tenure) = open(sim, dir, &batch.shape, &storages, &mut admit);
        assert_eq!(record.open, Opened::Cold, "premise: no owner file");
        let mut tenure = tenure.expect("premise: a tenure");
        let request = Request {
            op: Op::Fill,
            key: 0,
            version: 2,
            class: batch.pattern.class(0),
        };
        let rows = [timed::Row {
            offset_us: None,
            request,
        }];
        let bounds = Bounds {
            concurrency: NonZeroUsize::MIN,
            cut_us: u64::MAX,
            cut: "limit",
            phase: "newer",
            filling: true,
            ends: Ends::AtPoll,
        };
        let mut ops = Local::new(sim, &mut tenure, batch.pattern.seed, classes).unwrap();
        let mut take = |sample: Sample| served("newer", &sample);
        let rows = (rows.as_slice(), classes);
        let filled = timed::run(
            &mut ops,
            &mut ticking(),
            rows,
            Mode::Closed,
            bounds,
            &mut take,
        );
        assert!(filled.is_ok(), "premise: the fill at version 2: {filled:?}");
        drop(ops);
        let mut admit = || Ok(());
        clean_stop(sim, tenure, &mut admit).expect("premise: a clean stop");
    };
    let Watched { ran, text, .. } = watched(&batch, dir, &mut newer);
    let unsummed = "hit: get of key 0 hit with no sum of a complete read at its version";
    assert_eq!(ran.cut, Some(Cut::new(unsummed)));
    let words: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(words, [Opened::Cold, Opened::Warm]);
    assert_eq!(ran.lines.len(), 1, "{text}");
    assert!(
        text.starts_with("\nBATCH ") && !text.contains("WORK"),
        "{text}"
    );

    let scratch = Scratch::new();
    let Watched { ran, text, .. } = watched(&batch, scratch.path(), &mut |_| {});
    assert_eq!(ran.cut, None, "{text}");
    assert_eq!(ran.lines.len(), 2, "{text}");
}

/// A filled key that the warm tenure does not serve cuts a run with the word `each` at that key, and a run with a count can pass it by. Behind the fill stretch's clean stop the case removes the owner file, and a cold tenure of its own fills every one of the 24 keys but key 5 and ends with a clean stop, so the hit stretch's tenure opens warm and serves every filled key but that one. With the word `each` the run is cut in words that name the key, `hit: get of key 5 miss`, with its tenure stopped, `BATCH` printed with the count of the fills and no `WORK`. With a count of 24 hits at seed 0 the same run is whole and prints both lines: no draw of [`DRAWS`] names key 5.
#[test]
fn a_filled_key_that_the_warm_tenure_does_not_serve_cuts_a_run_with_the_word_each_at_that_key() {
    const GONE: u64 = 5;
    assert!(!DRAWS.contains(&GONE), "premise: no draw names the key");
    let drawn = batch(Row::Hit, 0, (24, 24), 8);
    let each = each(0, 24, 8);
    let without = |batch: &Batch| {
        let classes = batch.shape.classes.as_slice();
        let scratch = Scratch::new();
        let dir = scratch.path();
        let mut away = |sim: &mut Sim<'_>| {
            std::fs::remove_file(dir.join(state::OWNER)).unwrap();
            let storages = Storages::default();
            let mut admit = || Ok(());
            let (record, tenure) = open(sim, dir, &batch.shape, &storages, &mut admit);
            assert_eq!(record.open, Opened::Cold, "premise: no owner file");
            let mut tenure = tenure.expect("premise: a tenure");
            let mut rows = fills(&batch.pattern, batch.pattern.keys).unwrap();
            rows.retain(|row| row.request.key != GONE);
            let bounds = Bounds {
                concurrency: NonZeroUsize::MIN,
                cut_us: u64::MAX,
                cut: "limit",
                phase: "others",
                filling: true,
                ends: Ends::AtPoll,
            };
            let mut ops = Local::new(sim, &mut tenure, batch.pattern.seed, classes).unwrap();
            let mut take = |sample: Sample| served("others", &sample);
            let rows = (rows.as_slice(), classes);
            let filled = timed::run(
                &mut ops,
                &mut ticking(),
                rows,
                Mode::Closed,
                bounds,
                &mut take,
            );
            assert!(filled.is_ok(), "premise: the other keys' fills: {filled:?}");
            drop(ops);
            let mut admit = || Ok(());
            clean_stop(sim, tenure, &mut admit).expect("premise: a clean stop");
        };
        let Watched { ran, text, .. } = watched(batch, dir, &mut away);
        let words: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
        assert_eq!(words, [Opened::Cold, Opened::Warm], "{text}");
        (ran, text)
    };
    let (ran, text) = without(&each);
    assert_eq!(ran.cut, Some(Cut::new("hit: get of key 5 miss")), "{text}");
    let stated = "BATCH {\"row\": \"hit\", \"seed\": 0, \"count\": 24, \"concurrency\": 8}";
    assert_eq!(ran.lines, [stated], "{text}");
    assert_eq!(text, format!("\n{stated}\n"), "no line behind BATCH");
    let (ran, text) = without(&drawn);
    assert_eq!(ran.cut, None, "{text}");
    let work = format!("WORK {}", folded(&drawn, DRAWS));
    assert_eq!(ran.lines, [stated.to_owned(), work], "{text}");
}

/// Each sample of a batch ends acknowledged, for a fill, or hit, for a get; every other end is a cut that names the phase, the operation, the key and the outcome.
#[test]
fn a_request_that_ends_otherwise_than_acknowledged_or_hit_is_a_cut() {
    let outcomes = [
        Outcome::Hit,
        Outcome::Miss,
        Outcome::Acked,
        Outcome::Refused,
        Outcome::Error,
    ];
    for op in [Op::Get, Op::Fill, Op::Invalidate] {
        for outcome in outcomes {
            let sample = Sample {
                intended_us: 1,
                start_us: 1,
                end_us: 2,
                op,
                key: 9,
                bytes: 4096,
                outcome,
            };
            let asked = matches!(
                (op, outcome),
                (Op::Get, Outcome::Hit) | (Op::Fill, Outcome::Acked)
            );
            let cut = format!("hit: {} of key 9 {}", op.word(), outcome.word());
            let ended = served("hit", &sample);
            assert_eq!(ended, if asked { Ok(()) } else { Err(Cut::new(cut)) });
        }
    }
}

/// Another open than the row asks ends the run ahead of its counted work. The owner file is removed behind the clean stop, so the second open of a row `hit` reads cold: the run is cut with that tenure stopped and no line printed. Where that tenure's stop fails, the failed stop stands behind the cut.
#[test]
fn an_open_that_reads_cold_where_the_row_asks_warm_cuts_the_run() {
    let batch = batch(Row::Hit, 7, (24, 64), 8);
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut between = |_: &mut Sim<'_>| std::fs::remove_file(dir.join(state::OWNER)).unwrap();
    let Watched {
        ran,
        text,
        sessions,
        ..
    } = watched(&batch, dir, &mut between);
    let asked = Cut::new("open cold where the row asks warm");
    assert_eq!(ran.cut, Some(asked));
    let words: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(words, [Opened::Cold, Opened::Cold]);
    assert!(ran.lines.is_empty() && text.is_empty(), "{text}");
    assert_eq!(sessions.len(), 3, "the cold tenure's driver ended");

    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut between = |_: &mut Sim<'_>| std::fs::remove_file(dir.join(state::OWNER)).unwrap();
    let acts = Acts {
        unstopped: Some(3),
        between: Some(&mut between),
        ..Acts::default()
    };
    let unstopped = acted(&batch, dir, acts).ran.cut;
    let joined = Cut::new("open cold where the row asks warm; stop stop-driver");
    assert_eq!(
        unstopped,
        Some(joined),
        "the stop that failed stands behind"
    );
}

/// A refused open ends the run with its reason code and no line: a session store that refuses its session refuses the cold open behind the zeroing.
#[test]
fn a_refused_open_cuts_the_run_with_its_reason_code() {
    let batch = batch(Row::Fill, 7, (24, 8), 8);
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &batch.shape);
    rig.store_refuses = true;
    let mut out = Vec::new();
    let ran = sent(&mut rig, scratch.path(), &batch, ticking(), &mut out);
    assert_eq!(ran.cut, Some(Cut::new("open refused store")));
    let words: Vec<Opened> = ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(words, [Opened::Refused]);
    assert!(ran.lines.is_empty() && out.is_empty());
}

/// For a refused open, the cell uses `cut.what` when `record.cut` is `Some(cut)`; otherwise it uses `open refused {reason_code}` with `record.reason_code` and includes `record.reason` when present. The cell appends any teardown failure to either form and marks the result unproven if `record.unproven` or `cut.unproven` is true.
#[test]
fn the_cut_of_a_refused_open_holds_its_reason_its_teardown_step_and_what_is_unproven() {
    let record =
        |reason: Option<&str>, stop: Option<&str>, unproven, cut: Option<Cut>| OpenRecord {
            open: Opened::Refused,
            reason_code: "store".to_owned(),
            reason: reason.map(str::to_owned),
            stop: stop.map(str::to_owned),
            generation: None,
            session: None,
            owner_file: false,
            fallback: false,
            unproven,
            cut,
        };
    let cut = |what: &str, unproven| Cut {
        what: what.to_owned(),
        unproven,
    };
    let cases = [
        (
            record(None, None, false, None),
            cut("open refused store", false),
        ),
        (
            record(Some("no session"), None, false, None),
            cut("open refused store no session", false),
        ),
        (
            record(None, Some("the driver's stop"), false, None),
            cut("open refused store; stop the driver's stop", false),
        ),
        (
            record(Some("no session"), Some("the driver's stop"), true, None),
            cut(
                "open refused store no session; stop the driver's stop",
                true,
            ),
        ),
        (
            record(None, None, true, None),
            cut("open refused store", true),
        ),
        (
            record(None, None, false, Some(Cut::new("limit"))),
            cut("limit", false),
        ),
        (
            record(None, None, false, Some(Cut::unproven("quiesce"))),
            cut("quiesce", true),
        ),
        (
            record(
                Some("no session"),
                Some("a step"),
                true,
                Some(Cut::new("limit")),
            ),
            cut("limit; stop a step", true),
        ),
    ];
    for (record, cut) in cases {
        assert_eq!(refused(&record), cut, "{record:?}");
    }
}

/// Whether the driver holds a write on the payload, past `prefix`, that it accepted and has not delivered.
fn outstanding(control: &SimControl, prefix: u64) -> bool {
    let mut held = Vec::new();
    for event in control.capture().events {
        match event {
            Captured::Submitted {
                token,
                operation,
                device,
                ..
            } => {
                if operation == Operation::Write && device.end() > prefix {
                    held.push(token);
                }
            }
            Captured::Delivered { token, .. } => held.retain(|held| *held != token),
        }
    }
    !held.is_empty()
}

/// Where a run's limit passes: at no reading, at the first reading behind the zeroing's driver, at the first reading behind a printed line, or at the first reading at which the standing driver holds a payload write outstanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Late {
    Never,
    Admission,
    Printed,
    Flight,
}

/// What a run of `row` left whose limit passes at `late`: the run, its text, and the sessions of its drivers with the count of each one's commands of `operation` on the payload.
fn limited(row: Row, late: Late, operation: Operation) -> (Ran, String, Vec<usize>) {
    let batch = Batch {
        limit_us: 1 << 40,
        ..batch(row, 7, (24, 8), 8)
    };
    let prefix = batch.shape.prefix().unwrap();
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &batch.shape);
    let watch = Watch::over(&mut rig);
    let seen = watch.clone();
    let printed = Cell::new(false);
    let clock = || {
        let passed = match late {
            Late::Never => false,
            Late::Admission => !seen.ended.borrow().is_empty(),
            Late::Printed => printed.get(),
            Late::Flight => {
                (seen.live.borrow().as_ref()).is_some_and(|control| outstanding(control, prefix))
            }
        };
        Some(if passed { 1 << 40 } else { 1 })
    };
    let mut out = Hooked {
        text: Vec::new(),
        at: |_: &[u8]| {
            printed.set(true);
            Ok(())
        },
    };
    let ran = sent(&mut rig, scratch.path(), &batch, clock, &mut out);
    assert!(!rig.attached(), "{late:?}: the run left a driver standing");
    let on_payload = |session: &Session| {
        let counted = |(asked, range): &&(Operation, DeviceRange)| {
            *asked == operation && range.end() > prefix
        };
        session.iter().filter(counted).count()
    };
    let sessions = watch.ended.take().iter().map(on_payload).collect();
    (ran, String::from_utf8(out.text).unwrap(), sessions)
}

/// A run whose limit passes is cut where it passes. Ahead of the zeroing's first write, it is cut with no driver started and no line. At the cold open's admission, behind the zeroing and the draw, it is cut with a refused open and no line. Between `BATCH` and the first counted start of a row `hit`, it is cut with `BATCH` printed, no `WORK` and no read on the payload in that tenure, where the uncut run reads there: the limit is read ahead of the first counted request and not behind the last. With a counted fill's write outstanding at the driver, it is cut with the tenure stopped, `BATCH` printed and no `WORK`, behind fewer payload writes than the uncut run makes: the limit is read among the counted fills, with work in flight, and a run that read it behind them would have made every write.
#[test]
fn a_limit_that_passes_cuts_the_run() {
    let mut late = batch(Row::Fill, 7, (24, 8), 8);
    late.limit_us = 3;
    let scratch = Scratch::new();
    let ran = acted(&late, scratch.path(), Acts::default());
    assert_eq!(ran.ran.cut, Some(Cut::new("limit")));
    assert!(ran.ran.opens.is_empty() && ran.ran.lines.is_empty() && ran.text.is_empty());
    assert!(ran.sessions.is_empty() && ran.draws.is_empty(), "no driver");

    let limit = Some(Cut::new("limit"));
    let batch_alone = |ran: &Ran, text: &str| {
        ran.lines.len() == 1 && text.starts_with("\nBATCH ") && !text.contains("WORK")
    };

    let (ran, text, sessions) = limited(Row::Fill, Late::Admission, Operation::Write);
    assert_eq!(ran.cut, limit);
    assert_eq!(words(&ran), [Opened::Refused], "the open's admission");
    assert_eq!(sessions.len(), 1, "the zeroing's driver alone");
    assert!(ran.lines.is_empty() && text.is_empty(), "{text}");

    let (whole, text, read) = limited(Row::Hit, Late::Never, Operation::Read);
    assert_eq!((whole.cut, whole.lines.len()), (None, 2), "{text}");
    assert!(read[2] > 0, "premise: the counted gets read the payload");
    let (ran, text, read) = limited(Row::Hit, Late::Printed, Operation::Read);
    assert_eq!(ran.cut, limit, "behind BATCH");
    assert_eq!(words(&ran), [Opened::Cold, Opened::Warm]);
    assert!(batch_alone(&ran, &text), "{text}");
    assert_eq!(read[2], 0, "no counted get started behind the limit");

    let (whole, text, written) = limited(Row::Fill, Late::Never, Operation::Write);
    assert_eq!((whole.cut, whole.lines.len()), (None, 2), "{text}");
    let (ran, text, cut) = limited(Row::Fill, Late::Flight, Operation::Write);
    assert_eq!(ran.cut, limit, "with a write outstanding");
    assert_eq!(words(&ran), [Opened::Cold]);
    assert!(batch_alone(&ran, &text), "{text}");
    assert!(
        0 < cut[1] && cut[1] < written[1],
        "a counted fill was in flight and the fills were cut short: {} of {}",
        cut[1],
        written[1]
    );
}

/// The simulated rig with one driver stop that ends unproven: the rig stops each driver, and the stop of count `at`, counted from 1, is then answered with an unproven cut, as the stop of a driver that may still reach the arena is. Every other call goes on to the rig, which is its own bench.
struct Unproven<'a> {
    sim: Sim<'a>,
    stops: u32,
    at: u32,
}

impl<'a> Rig<'a> for Unproven<'a> {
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
        self.sim.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(
        &mut self,
        volume: RigVolume<'_, 'a, Self::Disk>,
        captured: crate::storage::warm_cycle::Captured,
    ) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a> CellRig<'a> for Unproven<'a> {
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

    fn records(&mut self) -> Option<&mut binding::Records> {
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

    fn device_dir(&self) -> Result<super::super::cell::owner::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.stops += 1;
        let stopped = self.sim.stop_driver(disk);
        match self.stops == self.at {
            true => Err(Cut::unproven("stop-driver")),
            false => stopped,
        }
    }
}

impl<'a> Bench<'a> for Unproven<'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

/// A stop that fails cuts the run. Where the owner's stop behind `WORK` ends its driver with a refusal, both lines stand beside the cut, for each row. Where the clean stop of a row `hit` ends its driver with a refusal, the run is cut ahead of the hit stretch, with one open and no line. A cut request holds the stop that failed behind it, and the lines received beside that cut are `BATCH` alone, for a cut fill of row `fill` and for a cut get of row `hit`. A stop that ends unproven keeps that in the run's cut: where the stop behind `WORK` ends so, the cut is the unproven one beside both lines, and where it ends so behind a cut fill, the joined cut is unproven. A stop that the rig refuses outright is no unproven one.
#[test]
fn a_stop_that_fails_cuts_the_run() {
    let unstopped = |batch: &Batch, stop| {
        let scratch = Scratch::new();
        let acts = Acts {
            unstopped: Some(stop),
            ..Acts::default()
        };
        acted(batch, scratch.path(), acts)
    };
    let refused = Some(Cut::new("stop-driver"));
    let fill = batch(Row::Fill, 7, (24, 8), 8);
    let hit = batch(Row::Hit, 7, (24, 64), 8);
    for (batch, last) in [(&fill, 2), (&hit, 3)] {
        let ran = unstopped(batch, last);
        assert_eq!(ran.ran.cut, refused, "{:?}", batch.row);
        assert_eq!(ran.ran.lines.len(), 2, "{:?}: both lines", batch.row);
    }
    let ran = unstopped(&hit, 2);
    assert_eq!(ran.ran.cut, refused, "the clean stop");
    let words: Vec<Opened> = ran.ran.opens.iter().map(|open| open.open).collect();
    assert_eq!(words, [Opened::Cold], "the hit stretch opens nothing");
    assert!(ran.ran.lines.is_empty() && ran.text.is_empty());

    let mut small = batch(Row::Fill, 7, (40, 8), 8);
    small.shape.bytes = small.shape.prefix().unwrap() + (512 << 10);
    let unfilled = unstopped(&small, 2);
    let cut = unfilled.ran.cut.expect("a cut").what;
    assert!(
        cut.starts_with("fill: fill of key ") && cut.ends_with(" refused; stop stop-driver"),
        "{cut}"
    );
    let batch_alone = |lines: &[String], text: &str| {
        lines.len() == 1 && text.starts_with("\nBATCH ") && !text.contains("WORK")
    };
    let unproven = |batch: &Batch| {
        let scratch = Scratch::new();
        let arena = batch.shape.arena(TestPlatform::heap(4096));
        let mut bench = Unproven {
            sim: Sim::shaped(&arena, &batch.shape),
            stops: 0,
            at: 2,
        };
        let mut out = Vec::new();
        let ran = sent(&mut bench, scratch.path(), batch, ticking(), &mut out);
        assert!(!bench.sim.attached(), "the run left a driver standing");
        ran
    };
    let ran = unproven(&fill);
    let kept = Some(Cut::unproven("stop-driver"));
    assert_eq!(ran.cut, kept, "a stop that ends unproven behind WORK");
    assert_eq!(ran.lines.len(), 2, "both lines beside it");
    let joined = unproven(&small).cut.expect("a cut");
    assert!(
        joined.unproven && joined.what.ends_with(" refused; stop stop-driver"),
        "an unproven stop behind a cut fill: {joined:?}"
    );
    assert!(
        batch_alone(&unfilled.ran.lines, &unfilled.text),
        "the lines received beside a cut fill and a failed stop: {}",
        unfilled.text
    );
    let scratch = Scratch::new();
    let arena = hit.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &hit.shape);
    rig.stop_refused_at = Some(3);
    let media: Media = rig.media.clone();
    let prefix = usize::try_from(hit.shape.prefix().unwrap()).unwrap();
    let mut out = Hooked {
        text: Vec::new(),
        at: |_: &[u8]| {
            let mut bytes = media.borrow_mut();
            bytes[prefix..].iter_mut().for_each(|byte| *byte = !*byte);
            Ok(())
        },
    };
    let ran = sent(&mut rig, scratch.path(), &hit, ticking(), &mut out);
    let text = String::from_utf8(out.text).unwrap();
    assert!(
        batch_alone(&ran.lines, &text),
        "the lines received beside a cut get and a failed stop: {text}"
    );
    let cut = ran.cut.expect("a cut").what;
    assert!(
        cut.starts_with("hit: get of key ") && cut.ends_with(" error; stop stop-driver"),
        "{cut}"
    );
}

/// A line that the output refuses cuts the run with its tenure stopped, and `lines` holds the lines that were printed alone: none where `BATCH` is refused, ahead of the counted requests, and `BATCH` alone where `WORK` is refused behind requests that all ended as the row asks. The output refuses that one line and would take every later one, so a run that went on behind a refused `BATCH` would leave its `WORK` line in the output and no cut.
#[test]
fn a_line_that_the_output_refuses_cuts_the_run() {
    for (row, printed) in [(Row::Fill, 0), (Row::Fill, 1), (Row::Hit, 0), (Row::Hit, 1)] {
        let batch = batch(row, 7, (24, 64), 8);
        let scratch = Scratch::new();
        let arena = batch.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &batch.shape);
        let mut taken = 0;
        let mut out = Hooked {
            text: Vec::new(),
            at: |_: &[u8]| {
                taken += 1;
                match taken == printed + 1 {
                    true => Err(std::io::ErrorKind::BrokenPipe.into()),
                    false => Ok(()),
                }
            },
        };
        let ran = sent(&mut rig, scratch.path(), &batch, ticking(), &mut out);
        assert!(!rig.attached(), "{row:?}: the cut tenure is stopped");
        let refused = Cut::new("standard output: BrokenPipe");
        assert_eq!(ran.cut, Some(refused), "{row:?}");
        let text = String::from_utf8(out.text).unwrap();
        assert_eq!(ran.lines.len(), printed, "{row:?}: {text}");
        let lines: String = ran.lines.iter().map(|line| format!("\n{line}\n")).collect();
        assert_eq!(text, lines, "{row:?}");
        assert!(!text.contains("WORK"), "{row:?}: {text}");
    }
}

/// The most reads on the payload, past `prefix`, that a driver held accepted and undelivered at once among the commands it accepted behind its first `ahead`.
fn counted_peak(events: &[Captured], ahead: usize, prefix: u64) -> usize {
    let (mut accepted, mut peak, mut held) = (0usize, 0usize, Vec::new());
    for event in events {
        match event {
            Captured::Submitted {
                token,
                operation,
                device,
                ..
            } => {
                accepted += 1;
                if accepted > ahead && *operation == Operation::Read && device.end() > prefix {
                    held.push(*token);
                    peak = peak.max(held.len());
                }
            }
            Captured::Delivered { token, .. } => held.retain(|held| held != token),
        }
    }
    peak
}

/// A batch holds its concurrency in flight among its counted requests. Over one load of fills, the driver of a row `hit`'s counted tenure holds more payload reads accepted and undelivered at once at concurrency 8 than at concurrency 1, counted behind the commands it had accepted at `BATCH`, so the open's own commands, which stand ahead of that line, add to neither figure; and both runs print one digest. A get submits its reads at its start, so the reads in flight follow the gets in flight; a fill's writes wait for the loop's settle, and the cases of the slots hold the fills in flight through the timed loop.
#[test]
fn a_row_of_hits_at_concurrency_8_holds_more_reads_in_flight_than_at_concurrency_1() {
    let most = |concurrency| {
        let batch = batch(Row::Hit, 7, (24, 64), concurrency);
        let prefix = batch.shape.prefix().unwrap();
        let scratch = Scratch::new();
        let ran = acted(&batch, scratch.path(), Acts::default());
        assert_eq!(ran.ran.cut, None, "concurrency {concurrency}");
        let (driver, ahead) = ran.places[0];
        let events = ran.captures.last().expect("the counted tenure's driver");
        assert_eq!(driver + 1, ran.captures.len(), "BATCH in the last tenure");
        let peak = counted_peak(events, ahead, prefix);
        (peak, ran.ran.lines[1].clone())
    };
    let ((alone, first), (together, second)) = (most(1), most(8));
    assert!(alone > 0, "premise: a counted get reads the payload");
    assert!(together > alone, "{together} at 8, {alone} at 1");
    assert_eq!(first, second);
}

/// A batch that does not fit is cut ahead of its first stretch, over a bench that notes every call and is called by none, with no open and no line: a batch of no concurrency; one of 5362 fills in flight, the least count at which fills of the largest class, each with its metadata and its body, would stage past the cell's bound of 1 GiB; one whose shape and pattern hold a class with a body of 0 bytes, the first class or the second, cut in the words of the cell's five-phase runner with the class's index; one whose shape holds another length in a class than its pattern does, at an index both hold; a row `hit` of no fills, whose first draw would be below 0; and a row `hit` of no hits. The batch holds its fills once, as its pattern's keys, so no batch holds two counts of them that differ. A row `fill` counts its fills alone, so it runs whole with a count of hits of 0.
#[test]
fn a_batch_that_does_not_fit_starts_no_stretch() {
    let fill = || batch(Row::Fill, 7, (24, 8), 8);
    let mut none = fill();
    none.shape.concurrency = 0;
    let mut wide = fill();
    wide.shape.concurrency = 5362;
    let bodiless = |class: usize| {
        let mut unfit = fill();
        unfit.shape.classes[class].body = 0;
        let classes = unfit.shape.classes.clone();
        unfit.pattern = Pattern::new(7, 24, classes, &WEIGHTS).unwrap();
        unfit
    };
    let mut resized = fill();
    resized.shape.classes[0].body += 1;
    let mut unfilled = batch(Row::Hit, 7, (24, 8), 8);
    unfilled.pattern.keys = 0;
    let unread = batch(Row::Hit, 7, (24, 0), 8);
    let cases = [
        (none, "concurrency"),
        (wide, "staged: 5362 fills of 200256 bytes pass 1073741824"),
        (bodiless(0), "class 0: a body of 0 bytes"),
        (bodiless(1), "class 1: a body of 0 bytes"),
        (resized, "classes"),
        (unfilled, "counts"),
        (unread, "counts"),
    ];
    for (unfit, cut) in cases {
        let scratch = Scratch::new();
        let (mut bench, mut out) = (Noting::default(), Vec::new());
        let ran = sent(&mut bench, scratch.path(), &unfit, ticking(), &mut out);
        assert_eq!(ran.cut, Some(Cut::new(cut)), "{:?}", unfit.row);
        assert!(
            bench.0.is_empty(),
            "{cut}: a call on the bench: {:?}",
            bench.0
        );
        assert!(ran.opens.is_empty() && ran.lines.is_empty(), "{cut}");
        assert!(out.is_empty(), "{cut}: no line");
    }
    let (ran, out) = ran(&batch(Row::Fill, 7, (24, 0), 8));
    assert_eq!(ran.cut, None, "{out}");
    assert_eq!(ran.lines.len(), 2, "{out}");
}

/// A bench that notes every call the runner makes on it and runs none: each stretch and each draw answers with the cut `called`.
#[derive(Default)]
struct Noting(Vec<&'static str>);

impl<'a> Bench<'a> for Noting {
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        self.0.push("admits");
        Ok(dir.to_owned())
    }

    fn held(&mut self) -> Option<PathBuf> {
        self.0.push("held");
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        _: &mut Runner<'_, C>,
        _: Stretch,
    ) -> Result<(), Cut> {
        self.0.push("over");
        Err(Cut::new("called"))
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        self.0.push("draw");
        Err(Cut::new("called"))
    }
}

/// A row `hit` that cannot run is cut by its fit, ahead of any call on the bench, whatever built the batch. A row of one hit whose pattern holds 0 keys, written behind the pattern's constructor, would draw its hit below no fill: it is the cut `counts`. A row whose shape has no warm guard, and one whose guard cannot be computed, would be zeroed and filled ahead of a second open that cannot read warm: each is the cut `guard`. The bench notes every call and is called by none of them. The same batch with its fills, and with a shape that has a warm guard, reaches the bench, and a row `fill` over the shape with no warm guard does as well, since it opens cold alone.
#[test]
fn a_row_hit_with_no_fill_or_no_warm_guard_is_cut_ahead_of_any_call_on_the_bench() {
    let sent_over = |batch: &Batch| {
        let scratch = Scratch::new();
        let (mut bench, mut out) = (Noting::default(), Vec::new());
        let ran = sent(&mut bench, scratch.path(), batch, ticking(), &mut out);
        assert!(ran.opens.is_empty() && ran.lines.is_empty() && out.is_empty());
        (ran.cut.map(|cut| cut.what), bench.0)
    };
    let cut = |what: &str| (Some(what.to_owned()), Vec::new());
    let mut unfilled = batch(Row::Hit, 7, (24, 1), 8);
    unfilled.pattern.keys = 0;
    assert_eq!(unfilled.count(), 1, "one hit");
    assert_eq!(sent_over(&unfilled), cut("counts"), "no fill");
    let mut cold = batch(Row::Hit, 7, (24, 8), 8);
    cold.shape.bytes = 3 << 40;
    assert_eq!(cold.shape.guard(), Ok(None), "premise: no warm guard");
    assert_eq!(sent_over(&cold), cut("guard"), "no warm guard");
    let mut tiny = batch(Row::Hit, 7, (24, 8), 8);
    tiny.shape.bytes = 4096;
    assert!(tiny.shape.guard().is_err(), "premise: no guard computed");
    assert_eq!(sent_over(&tiny), cut("guard"), "no guard computed");
    let reached = |batch: &Batch| {
        let (cut, calls) = sent_over(batch);
        assert_eq!(cut.as_deref(), Some("called"), "{:?}", batch.row);
        assert_eq!(calls.first(), Some(&"admits"), "{:?}", batch.row);
    };
    reached(&batch(Row::Hit, 7, (24, 1), 8));
    cold.row = Row::Fill;
    reached(&cold);
}

/// A count whose room passes the address space is refused with the cut `memory` ahead of the allocator: the rows of the fills, the rows of the hits, the slots of a room and the sums of its reads. A count that fits is given room for every row, slot and flight, and holds none yet.
#[test]
fn a_count_whose_room_passes_the_address_space_is_the_cut_memory() {
    let batch = batch(Row::Hit, 7, (24, 8), 8);
    let memory = Some(Cut::new("memory"));
    assert_eq!(fills(&batch.pattern, u64::MAX).err(), memory);
    assert_eq!(
        hits(&batch.pattern, 24, Hits::Drawn(u64::MAX)).err(),
        memory
    );
    assert_eq!(Room::reserved(usize::MAX, 8).err(), memory, "the slots");
    assert_eq!(Room::reserved(8, usize::MAX).err(), memory, "the sums");
    let rows = hits(&batch.pattern, 24, Hits::Drawn(500)).unwrap();
    assert_eq!(rows.len(), 500);
    let Ok(room) = Room::reserved(500, 8) else {
        panic!("room for 500 starts");
    };
    assert!(room.slots.capacity() >= 500 && room.flights.capacity() >= 8);
    assert!(room.slots.is_empty() && room.flights.is_empty());
}

/// Each reservation of a run can be refused, and its refusal is the cut `memory` ahead of its stretch's open. A stretch asks for five: its rows, the two vectors of its reads' sums, its slots and its flights. The case refuses each in turn, as the allocator would. One of the fill stretch ends the run behind the zeroing with no open: the zeroing's driver is the only one that ran. One of the hit stretch ends the run behind the fill stretch's clean stop, whose owner file stands, with the cold open alone and no driver standing. Either prints no line. A run that is refused nothing asks for five reservations a stretch and no more.
#[test]
fn a_refused_reservation_cuts_the_run_ahead_of_its_stretch_s_open() {
    const EACH: u32 = 5;
    for (row, stretches) in [(Row::Fill, 1), (Row::Hit, 2)] {
        let batch = batch(row, 7, (24, 64), 8);
        for refused in 0..EACH * stretches {
            let scratch = Scratch::new();
            REFUSED.set(Some(refused));
            let ran = acted(&batch, scratch.path(), Acts::default());
            let asked = REFUSED.take();
            assert_eq!(asked, None, "{row:?} {refused}: the reservation was asked");
            let cut = ran.ran.cut.as_ref();
            assert_eq!(cut, Some(&Cut::new("memory")), "{row:?} {refused}");
            assert!(ran.ran.lines.is_empty(), "{row:?} {refused}");
            assert!(ran.text.is_empty(), "{row:?} {refused}: {}", ran.text);
            let opened: Vec<Opened> = ran.ran.opens.iter().map(|open| open.open).collect();
            if refused < EACH {
                assert!(opened.is_empty(), "{row:?} {refused}: {opened:?}");
                assert_eq!(ran.sessions.len(), 1, "{refused}: the zeroing's driver");
            } else {
                assert_eq!(opened, [Opened::Cold], "{row:?} {refused}");
                assert_eq!(ran.sessions.len(), 2, "{refused}: the fill tenure's too");
                let (_, session, _) = owner_of(scratch.path());
                assert_eq!(Some(session), ran.ran.opens[0].session, "{refused}");
            }
        }
        let scratch = Scratch::new();
        REFUSED.set(Some(EACH * stretches));
        let whole = acted(&batch, scratch.path(), Acts::default());
        let left = REFUSED.take();
        assert_eq!(left, Some(0), "{row:?}: five reservations a stretch");
        assert_eq!(whole.ran.cut, None, "{row:?}");
    }
}

/// Two private directories of a case, each furnished as a cell's state directory: `state`, whose owner lock the case takes, and another. [`Swapped::swap`] renames the state directory aside and the other one to its path. The three names stand in one directory of mode 0700 of the case's own, so no other account can take the state directory's name while the swap leaves it free, also where the scratch base is a sticky directory that others can write. The drop of that directory removes what stands in it, by whatever name.
pub(super) struct Swapped {
    pub(super) state: Scratch,
    other: PathBuf,
    aside: PathBuf,
    before: Vec<Entry>,
    swapped: Cell<bool>,
    _outer: Scratch,
}

impl Swapped {
    pub(super) fn new() -> Self {
        let outer = Scratch::new();
        let made = |name| crate::scratch::own_dir(outer.path(), name, 0o700);
        let (state, other) = (Scratch(made("state")), made("other"));
        furnished(state.path(), "the locked cell");
        furnished(&other, "another cell");
        let before = entries(&other);
        Self {
            state,
            other,
            aside: outer.path().join("aside"),
            before,
            swapped: Cell::new(false),
            _outer: outer,
        }
    }

    /// The other directory takes the state directory's path. A case calls it once.
    pub(super) fn swap(&self) {
        assert!(!self.swapped.replace(true), "one swap");
        std::fs::rename(self.state.path(), &self.aside).unwrap();
        std::fs::rename(&self.other, self.state.path()).unwrap();
    }

    /// Where the directory the lock holds stands now.
    pub(super) fn held(&self) -> &Path {
        match self.swapped.get() {
            true => &self.aside,
            false => self.state.path(),
        }
    }

    /// Where the other directory stands now.
    pub(super) fn another(&self) -> &Path {
        match self.swapped.get() {
            true => self.state.path(),
            false => &self.other,
        }
    }

    /// The other directory's entries as the case made them, and as they stand now.
    pub(super) fn other(&self) -> (&[Entry], Vec<Entry>) {
        (&self.before, entries(self.another()))
    }
}

/// A bench over the simulated rig that holds the owner lock of its state directory, as the bench over a bound volume does. It admits the directory and holds its path as the cell's sessions do, and its draw refuses, as the cell's draw does, a state path that leads to another directory than the one the lock holds. It notes the count of the clock's readings at its draw and ahead of the hit stretch, and runs `behind` at the end of a draw that passed.
struct Locked<'a, 'l> {
    sim: Sim<'a>,
    lock: &'l mut OwnerLock,
    readings: &'l Cell<u32>,
    noted: Vec<u32>,
    behind: Option<&'l dyn Fn()>,
}

impl<'a> Bench<'a> for Locked<'a, '_> {
    fn admits(&mut self, dir: &Path) -> Result<PathBuf, Cut> {
        Sessions::new(self.lock).admits(dir)
    }

    fn held(&mut self) -> Option<PathBuf> {
        Sessions::new(self.lock).held()
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        if stretch == Stretch::Hit {
            self.noted.push(self.readings.get());
        }
        run.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        binding::state_held(Some(self.lock), self.lock.0.state_dir()).map_err(Cut::new)?;
        self.noted.push(self.readings.get());
        if let Some(behind) = self.behind.take() {
            behind();
        }
        Ok(())
    }
}

/// Where another directory takes the state directory's path: at no point, at the end of the draw, or at one reading of the run's clock, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Never,
    Drawn,
    Reading(u32),
}

/// What a run over a locked bench left: the run, the readings its bench noted, the other directory's entries as made and behind the run, the names in the held directory ahead of the run and behind it, and the held directory's owner file.
struct Moved {
    ran: Ran,
    noted: Vec<u32>,
    other: (Vec<Entry>, Vec<Entry>),
    held: (Vec<String>, Vec<String>),
    owner: Option<String>,
}

/// Runs `batch` over a [`Locked`] bench whose state directory another directory takes the path of at `at`.
fn moved(batch: &Batch, at: At) -> Moved {
    let dirs = Swapped::new();
    let mut lock = OwnerLock::acquire(dirs.state.path()).unwrap();
    let before = names(dirs.held());
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let readings = Cell::new(0);
    let swap = || dirs.swap();
    let mut bench = Locked {
        sim: Sim::shaped(&arena, &batch.shape),
        lock: &mut lock,
        readings: &readings,
        noted: Vec::new(),
        behind: (at == At::Drawn).then_some(&swap as &dyn Fn()),
    };
    let clock = || {
        readings.set(readings.get() + 1);
        if at == At::Reading(readings.get()) {
            swap();
        }
        Some(u64::from(readings.get()))
    };
    let mut out = Vec::new();
    let ran = sent(&mut bench, dirs.state.path(), batch, clock, &mut out);
    assert!(
        !bench.sim.attached(),
        "{at:?}: the run left a driver standing"
    );
    let noted = std::mem::take(&mut bench.noted);
    drop(bench);
    let (kept, stands) = dirs.other();
    Moved {
        ran,
        noted,
        other: (kept.to_vec(), stands),
        held: (before, names(dirs.held())),
        owner: state::read(dirs.held(), state::OWNER).unwrap(),
    }
}

/// Each open and the clean stop act in the directory the bench's owner lock holds. Another private directory, furnished as a cell's, takes the state directory's path at the end of the draw, or at any one reading of the clock from there to the end of the clean stop: ahead of the cold open's retirement of the owner file, among the fills, ahead of the clean stop and at each of its steps, and ahead of the warm open. It keeps every entry and byte, its owner file and its store among them. The run stays in the held directory: it opens cold with no owner file read, the clean stop publishes the owner file and its scope there, the warm open reads that file, and the run ends uncut with the work line of its seed.
#[test]
fn a_directory_that_takes_the_state_path_behind_the_draw_keeps_every_entry_and_the_run_stays_in_the_held_one()
 {
    let batch = batch(Row::Hit, 7, (6, 8), 2);
    let work = format!("WORK {}", expected(&batch));
    let whole = moved(&batch, At::Never);
    assert_eq!(whole.ran.cut, None);
    let [drawn, warm] = whole.noted[..] else {
        panic!("the draw and the hit stretch: {:?}", whole.noted);
    };
    assert!(drawn < warm, "the fill stretch reads the clock");
    let gone = [state::OWNER, crate::soak::STORE_DIR];
    let mut left: Vec<String> = (whole.held.0.iter())
        .filter(|name| !gone.contains(&name.as_str()))
        .cloned()
        .chain([state::OWNER, state::SCOPE].map(str::to_owned))
        .collect();
    left.sort();
    assert_eq!(whole.held.1, left, "premise: the run's own entries");
    let points = std::iter::once(At::Drawn).chain((drawn + 1..=warm).map(At::Reading));
    for at in points {
        let found = moved(&batch, at);
        let (before, behind) = &found.other;
        assert_eq!(behind, before, "{at:?}: the directory at the path");
        assert_eq!(found.ran.cut, None, "{at:?}");
        let opens: Vec<_> = (found.ran.opens.iter())
            .map(|open| (open.open, open.owner_file))
            .collect();
        let read = [(Opened::Cold, false), (Opened::Warm, true)];
        assert_eq!(opens, read, "{at:?}: both opens read the held directory");
        assert_eq!(found.ran.lines.last(), Some(&work), "{at:?}");
        assert_eq!(found.held.1, left, "{at:?}: the held directory");
        let owner = found.owner.as_deref().and_then(OwnerFile::parse);
        assert!(owner.is_some(), "{at:?}: the clean stop's owner file");
    }
}

/// `attached_at` and `loading` share an index for each `try_attach` attempt, including refusals. `attached_at` records the clock-call count before the attempt; `loading` counts subsequent steps that begin with an initializing volume until the next attempt. `turned` is called ahead of each step, which is a turn of the volume, with the count of the drivers that ended and the standing driver's control.
struct Strained<'a, 'c, const POLLS: usize> {
    sim: Sim<'a>,
    calls: &'c Cell<u64>,
    attached_at: Vec<u64>,
    loading: Vec<usize>,
    turned: Option<Turned<'c>>,
}

impl<'a, const POLLS: usize> Rig<'a> for Strained<'a, '_, POLLS> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = Patience::Polls(POLLS);

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        if let (Some(turned), Some(control)) = (&mut self.turned, self.sim.control()) {
            turned(self.sim.stops as usize, control);
        }
        if volume.readiness().initializing()
            && let Some(polls) = self.loading.last_mut()
        {
            *polls += 1;
        }
        self.sim.step(volume, out);
        // On the first `try_attach` attempt, both simulation steps count as one loading poll when the volume is still initializing after the first step.
        if self.loading.len() == 1 && volume.readiness().initializing() {
            self.sim.step(volume, out);
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(
        &mut self,
        volume: RigVolume<'_, 'a, Self::Disk>,
        captured: crate::storage::warm_cycle::Captured,
    ) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a, const POLLS: usize> CellRig<'a> for Strained<'a, '_, POLLS> {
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

    fn records(&mut self) -> Option<&mut binding::Records> {
        self.sim.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.attached_at.push(self.calls.get());
        self.loading.push(0);
        self.sim.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn device_dir(&self) -> Result<super::super::cell::owner::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

impl<'a, const POLLS: usize> Bench<'a> for Strained<'a, '_, POLLS> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

struct Paced {
    ran: Ran,
    text: String,
    calls: u64,
    attached_at: Vec<u64>,
    loading: Vec<usize>,
    stops: u32,
    attached: bool,
    owner: bool,
}

#[derive(Clone, Copy, Default)]
struct Pace {
    missing: Option<u64>,
    refused_stop: Option<u32>,
}

/// Clock readings use one-based call numbers. A call that returns `None` still consumes its number.
fn paced<const POLLS: usize>(batch: &Batch, pace: Pace) -> Paced {
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let calls = Cell::new(0);
    let mut bench = Strained::<POLLS> {
        sim: Sim::shaped(&arena, &batch.shape),
        calls: &calls,
        attached_at: Vec::new(),
        loading: Vec::new(),
        turned: None,
    };
    bench.sim.stop_refused_at = pace.refused_stop;
    let clock = || {
        calls.set(calls.get() + 1);
        (pace.missing != Some(calls.get())).then(|| calls.get())
    };
    let mut out = Vec::new();
    let ran = sent(&mut bench, scratch.path(), batch, clock, &mut out);
    let owner = state::read(scratch.path(), state::OWNER).unwrap();
    Paced {
        ran,
        text: String::from_utf8(out).unwrap(),
        calls: calls.get(),
        attached_at: bench.attached_at,
        loading: bench.loading,
        stops: bench.sim.stops,
        attached: bench.sim.attached(),
        owner: owner.is_some(),
    }
}

fn last_open(ran: &Ran) -> (Opened, &str, Option<&str>) {
    let last = ran.opens.last().expect("an open");
    let cut = last.cut.as_ref().map(|cut| cut.what.as_str());
    (last.open, last.reason_code.as_str(), cut)
}

/// On the simulated disk, poll `WARM_POLLS` completes the warm load of the checkpoint that the 24 fills of [`hit_row`] leave.
const WARM_POLLS: usize = 12 + MARK_TICKS;

/// The mark stage takes three passes over the 24 restored entries at 16 entries a tick, and each pass after the
/// first starts in the tick that ends the pass before it.
const MARK_TICKS: usize = 3 * 24_usize.div_ceil(16) - 2;

fn hit_row() -> Batch {
    batch(Row::Hit, 7, (24, 64), 8)
}

fn words(ran: &Ran) -> Vec<Opened> {
    ran.opens.iter().map(|open| open.open).collect()
}

#[test]
fn a_hit_stretch_s_warm_load_that_outlasts_the_rig_s_patience_inside_the_limit_opens_warm() {
    let batch = hit_row();
    let ample = paced::<{ 1 << 20 }>(&batch, Pace::default());
    assert_eq!(ample.ran.cut, None, "{}", ample.text);
    assert_eq!(ample.loading[1], WARM_POLLS, "premise: the load's polls");
    let short = paced::<{ WARM_POLLS - 1 }>(&batch, Pace::default());
    assert_eq!(short.ran.cut, None, "{}", short.text);
    assert_eq!(words(&short.ran), [Opened::Cold, Opened::Warm]);
    assert_eq!(last_open(&short.ran), (Opened::Warm, "Open", None));
    assert_eq!((short.attached_at.len(), short.loading[1]), (2, WARM_POLLS));
    assert_eq!(short.ran.lines, ample.ran.lines);
    assert_eq!(short.ran.lines.len(), 2, "{}", short.text);
    assert_eq!(
        short.calls, ample.calls,
        "both runs read the clock as often"
    );
    assert!(!short.attached, "the run left a driver standing");
}

#[test]
fn a_limit_that_passes_in_a_hit_stretch_s_warm_wait_ends_the_wait_and_cuts_the_run_as_limit() {
    let batch = hit_row();
    let whole = paced::<{ WARM_POLLS - 1 }>(&batch, Pace::default());
    assert_eq!(whole.ran.cut, None, "{}", whole.text);
    let admitted = whole.attached_at[1];
    let last = WARM_POLLS as u64;
    let usage: Vec<&str> = super::given::USAGE.split_whitespace().collect();
    let usage = usage.join(" ");
    for turn in [1, 2, last] {
        let late = Batch {
            limit_us: admitted + turn,
            ..batch.clone()
        };
        let cut = paced::<{ WARM_POLLS - 1 }>(&late, Pace::default());
        assert_eq!(cut.ran.cut, Some(Cut::new("limit")), "turn {turn}");
        let refused = (Opened::Refused, "attach", Some("limit"));
        assert_eq!(last_open(&cut.ran), refused, "turn {turn}");
        assert_eq!(words(&cut.ran), [Opened::Cold, Opened::Refused]);
        let polls = (cut.attached_at.len(), cut.loading[1]);
        assert_eq!(polls, (2, turn as usize - 1), "turn {turn}");
        let readings = admitted + turn + 1;
        assert_eq!(cut.calls, readings, "turn {turn}: the fallback's admission");
        assert_eq!((cut.owner, cut.attached), (true, false), "turn {turn}");
        assert!(
            cut.ran.lines.is_empty() && cut.text.is_empty(),
            "turn {turn}"
        );
        let word = cut.ran.cut.map(|cut| cut.what).unwrap();
        let said = format!("the open shuts the warm volume and the run is cut with {word}.");
        assert_eq!(usage.matches(&said).count(), 1, "{said}");

        let unstopped = Pace {
            refused_stop: Some(cut.stops),
            ..Pace::default()
        };
        let unstopped = paced::<{ WARM_POLLS - 1 }>(&late, unstopped);
        let what = unstopped.ran.cut.as_ref().map(|cut| cut.what.as_str());
        let behind = "open refused Bootstrapping; stop stop-driver";
        assert_eq!(what, Some(behind), "turn {turn}");
        let refused = (Opened::Refused, "Bootstrapping", None);
        assert_eq!(last_open(&unstopped.ran), refused, "turn {turn}");
        let polls = (unstopped.attached_at.len(), unstopped.loading[1]);
        assert_eq!(polls, (2, turn as usize - 1), "turn {turn}");
        let readings = admitted + turn;
        assert_eq!(unstopped.calls, readings, "turn {turn}: no admission");
        let stands = (unstopped.owner, unstopped.attached);
        assert_eq!(stands, (true, false), "turn {turn}");
        let head = behind.split("; stop ").next().unwrap();
        let said = format!(
            "the open starts no fallback and the run is cut with {head}, the failed stop step behind it."
        );
        assert_eq!(usage.matches(&said).count(), 1, "{said}");
    }
    let under = Batch {
        limit_us: admitted + last + 1,
        ..batch.clone()
    };
    let warm = paced::<{ WARM_POLLS - 1 }>(&under, Pace::default());
    assert_eq!(words(&warm.ran), [Opened::Cold, Opened::Warm]);
    assert_eq!(warm.loading[1], WARM_POLLS);
    assert_eq!(warm.ran.cut, Some(Cut::new("limit")), "{}", warm.text);
    assert_eq!(warm.ran.lines.len(), 1, "{}", warm.text);
    assert!(!warm.attached, "the run left a driver standing");
}

#[test]
fn a_missing_reading_in_a_hit_stretch_s_warm_wait_cuts_the_run_behind_the_warm_volume_s_shut() {
    let batch = hit_row();
    let whole = paced::<{ WARM_POLLS - 1 }>(&batch, Pace::default());
    assert_eq!(whole.ran.cut, None, "{}", whole.text);
    let admitted = whole.attached_at[1];
    let usage: Vec<&str> = super::given::USAGE.split_whitespace().collect();
    let usage = usage.join(" ");
    for turn in [1, 2, WARM_POLLS as u64] {
        let missing = Pace {
            missing: Some(admitted + turn),
            ..Pace::default()
        };
        let cut = paced::<{ WARM_POLLS - 1 }>(&batch, missing);
        assert_eq!(cut.ran.cut, Some(Cut::new("clock")), "turn {turn}");
        let refused = (Opened::Refused, "warm-wait", Some("clock"));
        assert_eq!(last_open(&cut.ran), refused, "turn {turn}");
        let open = cut.ran.opens.last().unwrap();
        assert_eq!((open.fallback, open.stop.as_deref()), (false, None));
        let polls = (cut.attached_at.len(), cut.loading[1]);
        assert_eq!(polls, (2, turn as usize - 1), "turn {turn}");
        assert_eq!(cut.calls, admitted + turn, "turn {turn}: no later reading");
        assert_eq!((cut.owner, cut.attached), (true, false), "turn {turn}");
        assert!(
            cut.ran.lines.is_empty() && cut.text.is_empty(),
            "turn {turn}"
        );
        let word = cut.ran.cut.map(|cut| cut.what).unwrap();
        let said = format!("shuts the warm volume and cuts the run with {word}.");
        assert_eq!(usage.matches(&said).count(), 1, "{said}");

        let unstopped = Pace {
            refused_stop: Some(cut.stops),
            ..missing
        };
        let unstopped = paced::<{ WARM_POLLS - 1 }>(&batch, unstopped);
        let behind = Cut::new("clock; stop stop-driver");
        assert_eq!(unstopped.ran.cut, Some(behind), "turn {turn}");
        let stop = unstopped.ran.opens.last().unwrap().stop.as_deref();
        assert_eq!(stop, Some("stop-driver"), "turn {turn}");
        assert_eq!(unstopped.loading[1], turn as usize - 1, "turn {turn}");
        assert_eq!(unstopped.calls, admitted + turn, "turn {turn}");
    }
}
