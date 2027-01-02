//! What `measure` is given: the cell's base variables, the serial the caller admitted for the volume, the row, the seed, the fills and the hits, the workload file and the shape record of a run that names one, each read and checked ahead of any act on the device.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::super::cell::binding;
use super::super::cell::commands::Var;
use super::super::cell::inputs::{Base, Reader, Workload};
use super::super::cell::measure::{UNSTOPPED, clock_us};
use super::super::cell::owner::{Cpus, ENGINE_BUDGET, KEPT};
use super::super::cell::pattern::Pattern;
use super::super::cell::phases::Plan;
use super::super::cell::shape::{Arena, Record, dry_checked};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::workload::captured;
use super::kept::{self, Identity, Kept};
use super::record;
use super::requests::{Batch, Hits, Row};
use crate::storage::{IO_UNIT, LOCATOR_START_LIMIT};

pub(super) const USAGE: &str = "\
batch measure: a counted batch of fills, or of hits of the filled keys, against a bound EBS volume.
The owner runs from the kestrike test build under a fixture authority with harness-saved coverage, as the cell's
measure command runs it; no shipped binary serves here. A run overwrites the volume's metadata units and writes the
batch's objects inside KESTRIKE_CELL_BYTES, and removes the state directory's owner file and soak store: name a
disposable volume and a state directory of this cell alone. An admitted run removes its own record of an earlier
run and then the state directory's cell-record and cell-samples, ahead of the bind.
Row fill: a zeroing, a session draw and a cold open, then KESTRIKE_CELL_FILLS fills of the keys from 0 up, each at
version 1, in a closed loop at the workload's concurrency, then the owner's stop. Row hit: the same zeroing, draw,
open and fills, a clean stop and an open that must read warm on the draw's next session, then KESTRIKE_CELL_HITS
gets of filled keys that the seed draws, in the same closed loop, then the owner's stop. The draws repeat keys
and can leave a filled key read by no get. With KESTRIKE_CELL_HITS=each row hit sends, in the place of the
draws, one get of each filled key, in key order from 0 up, in the same closed loop: its count of hits is then
its count of fills, in BATCH, in the digest of WORK and in the record. With KESTRIKE_CELL_HITS=each row fill reads
back what its counted fills stored. Ahead of any act it refuses a class whose record's last unit holds fewer than 23
bytes of the body: 23 bytes in a row hold two whole words of 8 bytes, no two words of a record are equal, and so
a written unit has a byte that is not zero. Behind the zeroing of the metadata units and through its driver it
writes zeroes over the places that its keys' records take, from the first payload byte on, and reads them back: a
byte other than zero cuts the run. It then prints and flushes
  BLANK <commands>
the depth of both, the most commands that it has in flight at once, by the driver's queue, the slots that its
reservation limits keep and the arena's free receive buffers. That driver has stopped by then. The fills and the two
lines around them are those of a run with a count. Directly behind WORK, ahead of any turn of the volume, the run
reads those places once through the fills' own driver and holds that they show the record of each key. It then
stops cleanly, opens warm as row hit does and
sends one get of each key, in key order from 0 up, and where each is a hit with its key's bytes it prints and flushes
  READ <eight hexadecimal digits> <bytes> <bytes> <reads>
the digest that a row hit with the word prints for the same keys, and what the fills sent the device between BATCH
and WORK: the bytes written into the payload, the bytes written below it, and the reads. The run is cut with no
READ unless the first is the sum of the units that the keys' records take and the two others are 0, where the places
did not show each record whole directly behind WORK, and where a
read behind the fills ends past the blanked places. A WORK with no READ is no result of such a run. READ shows, for
the run's own tree and its own seed, that the record of each key stood on the device directly behind WORK, at places
where the run had read zeroes ahead of its cold open. A tree
whose fills send a byte twice, a read or a write below the payload gets no verdict here. The count takes the
commands of the run's own thread through the harness's drivers, and no reservation command: a command that another
thread or another driver sends among the fills is not counted, and the reading ends the run where it left wrong
bytes at the places. The session and the allocation that a record's header names, and the rest of its last unit, are
not held. The zeroing and the two opens each have a driver of their own: a tree that places one block
differently from open to open, and that leaves a write out besides, is two faults and is not shown. A fill that the owner does
not acknowledge, as where the batch's records pass the volume's payload, and a get that is no hit cut the run.
The warm open gives its load the command's limit: each turn of the load's wait starts with a reading of the
monotonic clock, and the load is polled in that turn while the reading stands under the limit. At a reading at
or past the limit with the load still running, the open shuts the warm volume and the run is cut with limit.
Where the warm volume's shut fails behind that reading, the open starts no fallback and the run is cut with open
refused Bootstrapping, the failed stop step behind it. At such a reading with the load verified and its replay
still pending, the open starts no fallback and the run is cut with open refused Replay. A reading that fails in
that wait, or stands below the reading before it, shuts the warm volume and cuts the run with clock.
Directly ahead of the first counted request the command prints and flushes
  BATCH {\"row\": .., \"seed\": .., \"count\": .., \"concurrency\": ..}
and, behind the end of the last counted request and one pass over the counted rows that folds their digest,
  WORK <eight hexadecimal digits>
a CRC-32C over the counted rows in their order: a fill adds its key and the count of the bytes of its acknowledged
record, a hit its key, the count of the bytes returned and their CRC-32C; each count and key enters as a
little-endian 64-bit number and a hit's CRC-32C as a little-endian 32-bit number. The stretch between the two
lines so holds that pass beside the requests. The fills ahead of a row hit's
gets print no line.
The command reads the monotonic clock for KESTRIKE_CELL_LIMIT_S alone and states no time.
Run the ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::batch::measure::measure --nocapture
Required variables:
  KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE, KESTRIKE_CELL_DEVICE, KESTRIKE_CELL_BYTES, KESTRIKE_CELL_STATE,
  KESTRIKE_CELL_LIMIT_S and KESTRIKE_CELL_WC_MANIFEST, each as the cell's measure command reads it, but that
  KESTRIKE_CELL_BYTES is held to no member of the workload file, and to at most 2^37 units of 4096 bytes, the
  most a volume of the format holds; with row hit, and with row fill and the word each, it gives a shape that has
  a warm guard, as the cell's measure command's text states one. KESTRIKE_CELL_STATE is spelled by its components alone:
  a doubled or a last slash and a component . are refused
  KESTRIKE_CELL_ROW          fill or hit
  KESTRIKE_CELL_SEED         a whole number below 2^64
  KESTRIKE_CELL_FILLS        the count of fills: 1 to 16777216, the most keys the cell's pattern holds, and at
                             most the workload's sizes.population_objects
  KESTRIKE_CELL_HITS         the count of hits, 1 to 16777216, or the word each, for one get of each filled key:
                             the counted gets of row hit, and with row fill the gets that read its fills back
                             behind WORK; row fill with a count sends none and records the count
  KESTRIKE_CELL_ADMITTED_SERIAL
                             the serial the caller admitted for the volume, not empty. The device probe
                             refuses, under KESTRIKE_CELL_DEVICE and ahead of the identity record and the bind,
                             a node whose serial reads otherwise and a bound volume of this boot whose mappings
                             record holds another serial. The cell's measure command compares nothing where
                             the variable is unset; this command refuses a caller that leaves it unset, since
                             it zeroes the head of the volume it binds and nothing else in its call says which
                             volume was meant. A word of another form than a serial's is refused by that
                             comparison, as another serial, and by no rule of form
  KESTRIKE_CELL_WORKLOAD     the workload file, an absolute path: a regular file of kind ebs, its last name no
                             symbolic link. The command takes its object sizes, metadata bytes, weights,
                             population and concurrency.
Optional: KESTRIKE_CELL_SHAPE, a shape record, an absolute path: a regular file of at most 1048576 bytes, its
last name no symbolic link, that holds the one JSON object the cell's measure command's text states for its
shape record. Every attach of the run then takes the record's values. The input check runs the build's attach
checks on them, as the cell's measure command does, and refuses with exit 2 a record those checks refuse, a
file that holds no such object and a longer file: no refusal falls back to the default. A record that the input
check refuses is refused ahead of any act; one that only the host or the live device refuses, as where the
host's hugepages do not hold its arena, the driver grants fewer table entries than table_depth or write_join is
above the device's largest transfer, ends the run with exit 1 behind the bind, with no attach at another shape
and no record. With the variable unset the run attaches at the harness's default: read_ops the larger of the
workload's concurrency and 2, read_commands 4, read_ahead 0, buffer_bytes 16384, table_depth 8 and
metadata_commands 1. The record of a run that ran whole states the shape the run attached at in its member
shape: the six values, with write_join where a named record states one that is not 0, best_fit and hold_full
each where it states true, and for a named record
the SHA-256 of the file's bytes as sha256; the default's shape has no sha256. The record of a run with
KESTRIKE_CELL_HITS=each states its count of fills as its hits and holds the member hit_keys with the word
each; the record of a run with a count of hits holds no such member. For row fill with the word the record's open,
reason_code and format_version are those of the cold open ahead of the fills, the members blank and read hold the
BLANK and the READ line, and read_open holds the word of the warm open ahead of the gets. A named record gives the run its
values alone: the storage poll stays the harness's own, and the buffer pools hold the counts that the harness's
rule gives over the record's values, as the cell's measure command's text states that rule. The run takes
neither the host plan's poll, nor its buffer counts, nor its bound on open writes, so a record of the product's
ebs members is not the product's whole attach.
The manifest, the workload file and a named shape file are each opened ahead of any act, by a walk of the path
from the root that follows at most 40 links: each must stand as a regular file whose last name is no symbolic
link, and one that is absent is refused with exit 2 under its variable. A file whose last name starts with
cell-batch. is refused
in any directory. The walk refuses a route that takes, in the state directory, a name the cell keeps there or
a name that starts with cell-batch., by whatever path, link or second mount it reaches that directory. It
refuses there as well a staging name at which the owner lock's acquisition sweeps an empty or a whole record
of its own user: authority.tmp, and authority-refused- or authority-unconfirmed- with 64 lowercase hexadecimal
digits and .tmp. A file that moves to such a name behind the first walk can still be swept. The walk
refuses a route any level of which is, by device and inode, an entry the state directory keeps or an entry
below a directory it keeps: a hard link of such a file or of such a link, and a second mount of such a
directory. Those entries are listed with no link followed, to 4 levels of directories below the state
directory and 4096 entries in all, the state directory's own among them; a state directory that holds more
is refused under KESTRIKE_CELL_STATE, in words that name the bound it passes. Each run that ran whole leaves one
record cell-batch.<run>.<cycle> there, which counts against that bound; a record whose line the checker has
printed is read by no later run and may be removed. A state directory that is yet
to be made keeps nothing: an input is then refused by its own last name alone.
The name of the run's record and the fixed names at which a step of the run removes or replaces an entry by
name (cell-record, cell-samples, cell-identity, cell-unstopped, cell-owner, cell-owner-scope, mappings,
cell-release and cell-discard), each also under the suffix .tmp, are looked up through any link there: an input
that one of them resolves to is refused, as in a directory that folds case the file stored under another spelling
of the name. The soak store's three names (soak-store, soak-store.kept and soak-store.removed), each also under the
suffix .tmp, are looked up the same way, and an input below a directory that one of them resolves to is refused:
the entries below that directory are listed as those below a directory the state directory keeps, inside the same
bounds. Every other name the state directory keeps by a prefix, cell-batch. and the soak store's further names,
its two markers among them, is known by that prefix as it is spelled, and a name that differs behind the prefix
alone is still kept: in a state directory that folds case, an input stored under another spelling of the prefix
can pass, so name a state directory that folds no case.
The command walks those paths again, twice, against the directory its admission lock holds, and compares devices
and inodes: an input whose path is gone, or leads to another file than the one the first walk opened, is
refused there with exit 2 under its variable. The first of the two stands inside the admission, under its owner
lock, ahead of the device's read and of the admission's removal of an abandoned claim mark, cell-identity.tmp.
The second stands behind the admission, ahead of the retirement of an earlier run's record and of the removal of
cell-record and cell-samples. Neither reads a byte again, and neither stands ahead of the sweep of its staging
names that the owner lock's acquisition runs. The command
keeps the directory of its admission open to its end. It takes the tenure's lock through a descriptor of the
directory it finds at the state path, only where that directory has the admitted one's device and inode, and holds
to the same device and inode the directory of that lock and of the lock it publishes under.
Where no tenure's lock is still held behind the release, it takes the lock it publishes under through the
directory it keeps open, and publishes only where the state path still names that directory. Under either lock
it publishes only where cell-identity, cell-identity.tmp, cell-record and cell-samples each name the entry, or
no entry, that they named behind the removal of cell-record and cell-samples: where another writer has put an
entry at one of the four or taken one away since, the command exits 1 and no record is published. Where another
directory took the state path ahead of the tenure, the tenure is refused
ahead of its lock, in the words of the cell's measure command, with no act of the tenure in that directory, the
command exits 1, and no record is published there. The bind ahead of the tenure and the release behind it each
take the owner lock by the state path's name: where another directory stands there, either can make a lock file
in it and sweep its staging names. Two limits
remain: a manifest that is replaced and put back between two of the walks is not seen, and a file that another
writer moves into the held directory between a walk and the removal behind it is not seen.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU, as the cell's measure command reads it. A
host with no IOMMU needs cma=0 with no numa_cma= on its kernel's command line and vm.enable_soft_offline=0:
the run refuses another ahead of its environment, with a reason that starts with registration: Frames:.
Exit 0: the batch ran whole, its lines were printed, every teardown step ended, the volume was released inside the
limit and the record cell-batch.<run>.<cycle> was published in the state directory. Exit 1: a refusal or a cut
behind the inputs, with no record published; a publication that fails is said and removes the file it installed
and no other: a file that stood at the record's name ahead of it, or that another writer put there, stays.
In two cases that record can stand all the same, and the checker then reads it: where its removal fails, which is
said, and where the unlock of the written file fails behind its rename, which leaves the command no file to remove
it by. A removal that fails at its unlink leaves the file at the record's name with .PID.aside behind it, PID being
the command's process number: the checker does not read it there, and only a later run of the same run, cycle and
process number clears it.
Exit 2: this text, with no act on the device. A refusal of the inputs leaves nothing. Behind the state
directory's creation the command takes the directory's lifecycle lock, cell-lifecycle.lock, without waiting, as
the cell's measure command does, and keeps it until its tenure holds the owner lock, or until it has handed the
device back where no tenure does. While a start, a fill, a check, a stop or a measure command of the state
directory holds that lock, the command exits 2 ahead of the owner lock and binds nothing. A refusal of the state
directory, of the admission or of an input walked again against the admitted directory can leave the state
directory made with its lock files and its identity record, and leaves cell-record, cell-samples and the record
of an earlier run of this run and cycle as they stood: the checker then still reads that earlier record. So
does a retirement of that earlier record that is refused ahead of its unlink, as at an entry that is no regular
file. Two refusals with exit 2 leave that earlier record gone, and the checker then reads none. One is a
retirement that fails behind its unlink, at the directory's sync. The other stands under KESTRIKE_CELL_STATE
behind that retirement and behind the removal of cell-record and cell-samples, with no run made: the admitted
directory does not open or is not read, or its entry at cell-identity, cell-identity.tmp, cell-record or
cell-samples does not open. The gate of the
device kind refuses a workload of another kind than ebs, and a set KESTRIKE_CELL_ENI, with exit 2 in the words and
under the usage text of the cell's measure command.
Behind a driver stop that is unproven the command holds, past its limit, until the stop mark is written in the
state directory, as the cell's measure command does.";

/// The largest count of fills or of hits one batch takes. The cell's pattern holds at most this many keys, which bounds the fills; a count of hits takes the same bound, and the word `each` gives the count of the fills, so the bound holds the rows a batch holds in memory.
pub(super) const COUNT_MAX: u64 = 1 << 24;

/// The most bytes of a shape file, 1 MiB: the bound the cell's measure command holds its shape file to.
const SHAPE_BYTES: u64 = 1 << 20;

/// The inputs of one run: the cell's base, the serial the caller admitted for the volume, the batch, the workload file's path, the kind word and the SHA-256 of that file, which the batch's sizes were read from, the device and inode of the manifest and of the workload file, and, for a run that names a shape record, the path of its file with that file's device and inode, each from the descriptor that `given` opened the file by. The admitted serial is a word that is not empty, held to no form: the command's probe holds the volume's serial equal to it. The workload file's bytes and the shape file's were read by those descriptors. The batch's shape holds the record that was read of a named shape file, and no record for a run that names none: it is the shape every attach of the run takes, and the one the run's record states.
#[derive(Debug, Clone)]
pub(super) struct Given {
    pub(super) base: Base,
    pub(super) admitted_serial: String,
    pub(super) batch: Batch,
    pub(super) workload: PathBuf,
    pub(super) kind: String,
    pub(super) workload_sha256: String,
    pub(super) manifest_file: Identity,
    pub(super) workload_file: Identity,
    pub(super) shape_file: Option<(PathBuf, Identity)>,
}

/// The fixed names of the state directory at which a step of the run removes or replaces an entry by name, each by the constant of the module that owns the name, the cell's but for the mappings record's, which is the binder's: the cell's record and samples, which the cell's `begun` removes; the identity record of the admission; the stop mark, which a tenure's custody unlinks and installs; the owner file and its scope, which the zeroing, the opens and the clean stop remove and publish; the mappings record of the bind; the handoff directory; and the discard's name, to which the cell's discard moves the mappings record and which it unlinks. The lock file is none of them: the run opens it and removes or replaces no entry there. Nor are the staging names at which the acquisition of the owner lock sweeps a file, but for `mappings.tmp`, which is looked up as the mappings record's name under the suffix `.tmp`: `authority.tmp` and `authority-refused-` or `authority-unconfirmed-` with 64 lowercase hexadecimal digits and `.tmp`. The state directory keeps an entry at one of them by its name, through the binder's own rule, which the cell's `owned` rule asks and which `kept_name` holds through `owned`, and none of the three is looked up through a link, since the sweep removes no link. The soak store's names stand apart, in [`stores`]. The list is not every fixed name a step acts at: the store's two markers, `soak-store.retiring` and `soak-store.keeping`, stand in neither list.
const ACTED: [&str; 9] = [
    super::super::cell::record::RECORD,
    super::super::cell::record::SAMPLES,
    super::super::cell::record::IDENTITY,
    UNSTOPPED,
    state::OWNER,
    state::SCOPE,
    crate::bind::MAPPINGS_NAME,
    binding::HANDOFF,
    binding::DISCARD,
];

/// The soak store's names in the state directory at which a step of the run moves or removes a directory: the live store, by the soak module's constant, which the zeroing's store removal moves aside; the kept store, by the cell's constant, which that removal only admits and which the frame's recovery moves back to the live name or retires; and the removed store, the name a store is moved aside to and emptied under, which the cell builds from the live store's name and this suffix. The store's two markers, `soak-store.retiring` and `soak-store.keeping`, are also acted on by name and are not looked up: they are compared as spelled.
fn stores() -> [String; 3] {
    let live = crate::soak::STORE_DIR;
    [live.to_owned(), KEPT.to_owned(), format!("{live}.removed")]
}

/// The names that a gate looks up in the state directory for the run of `base`: the name of the run's record, each name of [`ACTED`] and each of [`stores`], and each one's name with the suffix `.tmp`. For a published file that is the staging name its publication writes and renames. For a directory, a store's or the handoff's, no step writes it: it is looked up because the cell's `owned` rule keeps it with the name. Each stands with the word whether it is one of the store's names, below which a directory that the name resolves to is reserved with every entry below it.
fn acted(base: &Base) -> Vec<(String, bool)> {
    let record = record::name(&base.run, base.cycle);
    let fixed = std::iter::once(record.as_str()).chain(ACTED);
    let fixed = fixed.map(|name| (name.to_owned(), false));
    let names = fixed.chain(stores().map(|name| (name, true)));
    names
        .flat_map(|(name, store)| [(format!("{name}.tmp"), store), (name, store)])
        .collect()
}

/// What a gate reads of the state directory at `dir` for the run of `base`: the entries a route of an input must not pass, among them what each name of [`acted`] resolves to there, and every entry below a directory that one of the soak store's names resolves to. The names of `acted` are the ones looked up, and not every name at which a step acts: the store's two markers are among the names kept as they are spelled, and the `.tmp` form of a directory's name is one no step writes. `made` says that the directory must stand. The first gate takes a state directory that is yet to be made as one that keeps nothing, and then refuses an input by the input's own last name alone; the second gate, inside the admission's probe and again behind the admission, reads the directory the admission lock holds and is the one that lists it.
///
/// # Errors
///
/// The name of the state directory's variable, the state directory's path as `base` spells it, and the reason of [`kept::Unlisted`]: the bound of [`Kept::read`] that the listing passes, or the kind of the error that kept the directory, an entry of it or an entry below a directory that one of the soak store's names resolves to from being read.
fn listed(dir: &Path, base: &Base, made: bool) -> Result<Kept, String> {
    let acted = acted(base);
    let read = match kept::directory(dir) {
        Ok(held) => Kept::read(&held, &acted),
        Err(error) if !made && error.kind() == std::io::ErrorKind::NotFound => Ok(Kept::default()),
        Err(error) => Err(error.into()),
    };
    read.map_err(|refused| {
        let (name, state) = (Reader::name("STATE"), base.state.display());
        format!("{name}: the state directory {state}: {refused}")
    })
}

/// `held_inputs` walks again the paths of the manifest, of the workload file and, for a run that names a shape record, of its shape file, against the state directory that the admission lock holds: `held` is the path of the lock's descriptor, by which that directory is listed. The command calls it twice: inside the admission's probe, under the admission's owner lock, ahead of the device's read and of the admission's removal of an abandoned claim mark, and behind the admission, ahead of the retirement of an earlier run's record and of the removal of the cell's record and samples. An input is so held against the entries of the directory those removals act in, whatever stood at the state path when [`given`] read it. Neither call stands ahead of the sweep of staging names that the owner lock's acquisition runs, and a file that moves to a removed name behind a call is not seen.
///
/// Each path is walked by [`Kept::opened`], as `given` walked it, so a route that a fresh `given` refuses is refused here. The file the walk opens is compared, by device and inode, with the one `given` opened: an input whose path is gone, or names another file by now, is refused, and so is the file that `given` read where the held directory keeps it by now. No byte is read again.
///
/// # Errors
///
/// Listing failures and listing-limit violations return the state-directory error from [`listed`]. If the walk refuses a variable's path or the path identifies a different file than the one read, the function returns the [`Reader::held`] error for that variable.
pub(super) fn held_inputs(given: &Given, held: &Path) -> Result<(), String> {
    let kept = listed(held, &given.base, true)?;
    let unchanged = |path: &Path, read: Identity| {
        let now = kept.opened(path);
        now.is_some_and(|(_, now)| now == read)
    };
    let (manifest, workload) = (given.manifest_file, given.workload_file);
    let manifest = unchanged(&given.base.wc_manifest, manifest);
    Reader::held(
        "WC_MANIFEST",
        given.base.wc_manifest.display(),
        ROUTE,
        manifest,
    )?;
    let workload = unchanged(&given.workload, workload);
    Reader::held("WORKLOAD", given.workload.display(), ROUTE, workload)?;
    let Some((path, read)) = &given.shape_file else {
        return Ok(());
    };
    Reader::held("SHAPE", path.display(), ROUTE, unchanged(path, *read))
}

const ROUTE: &str =
    "a path that leads to the file the input check opened, by no entry the state directory keeps";

/// `recorded` reads the shape record that a run names from `file`, the descriptor the walk of `path` handed out.
///
/// # Errors
///
/// The shape's variable with `path` and the rule of [`SHAPE_BYTES`] for a longer file, and with the kind of the read's error behind that rule for a read that fails; else the refusal of [`Record::parse`], which names the variable.
fn recorded(file: &File, path: &Path) -> Result<Record, String> {
    let mut bytes = Vec::new();
    let read = file.take(SHAPE_BYTES + 1).read_to_end(&mut bytes);
    let rule = format!("a regular file of at most {SHAPE_BYTES} bytes");
    let rule = match read {
        Ok(_) if bytes.len() as u64 <= SHAPE_BYTES => return Record::parse(&bytes),
        Ok(_) => rule,
        Err(error) => format!("{rule}: the read gave {:?}", error.kind()),
    };
    Err(Reader::refused("SHAPE", &path.display().to_string(), &rule))
}

/// `given` reads the variables through the cell's [`Reader`] and the workload file through [`Workload::parse`]. Of the file it takes the classes, the weights, the population and the concurrency. The state directory is spelled by its components alone, so the cell's checks of its last entry read that entry and not, behind a last slash, the directory a link there names. The manifest, the workload file and the shape file of a run that names one are each opened by [`Kept::opened`], against the state directory as it stands, and the bytes of the workload file and of the shape file are read by the descriptors that walk hands out. The shape holds `cpus` from its plan on: the pair that the command read on its own thread, which runs the owner, ahead of this check. On that pair the shape passes the build's attach checks as the cell's measure command applies them, and a run that opens warm behind its fills, row `hit` and row `fill` with the word `each`, takes a shape with a warm guard alone, since that open must read warm.
///
/// The shape's variable is optional. Unset, the shape holds no record and the run attaches at the harness's default. Set, it names a shape record by an absolute path. The record enters the shape directly ahead of the attach checks, which plan the named shape and refuse it in their own words, and behind the three checks ahead of them: the check of the metadata prefix plans from the shape's values and words its refusal under the workload's or the bytes' variable, so it runs on the default's values, and the checks of the population and of the warm guard read no value of a record. A named record is used or refused: no refusal leaves the default in its place.
pub(super) fn given(var: Var<'_>, cpus: Cpus) -> Result<Given, String> {
    let reader = Reader(var);
    let base = reader.base()?;
    let upward = |part| part == std::path::Component::ParentDir;
    let state = base.state.display();
    let rule = "the state directory is a path with no .. component";
    Reader::held("STATE", &state, rule, !base.state.components().any(upward))?;
    let spelled: std::path::PathBuf = base.state.components().collect();
    let rule = "a path with no doubled slash, no last slash and no component .";
    let plain = spelled.as_os_str() == base.state.as_os_str();
    Reader::held("STATE", &state, rule, plain)?;
    let row = reader.text("ROW")?;
    let row = Row::parse(&row).ok_or_else(|| Reader::refused("ROW", &row, "fill or hit"))?;
    let seed = reader.number("SEED")?;
    let fills = reader.number("FILLS")?;
    // The hits' variable is read once, and the one value is held to both forms: the word alone, as it is spelled, or a count in digits alone inside the bound. Every other value, one that is no UTF-8 among them, is refused in words that state both forms.
    let name = Reader::name("HITS");
    let stated = (reader.0)(&name).ok_or_else(|| format!("{name} is not set"))?;
    let rule = format!("1 to {COUNT_MAX}");
    Reader::held("FILLS", fills, &rule, (1..=COUNT_MAX).contains(&fills))?;
    let digits = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let hits = match stated.to_str() {
        Some(Hits::EACH) => Some(Hits::Each),
        Some(count) if digits(count) => (count.parse().ok())
            .filter(|count| (1..=COUNT_MAX).contains(count))
            .map(Hits::Drawn),
        _ => None,
    };
    let rule = format!("{rule}, or the word {}", Hits::EACH);
    let hits = hits.ok_or_else(|| Reader::refused("HITS", &stated.to_string_lossy(), &rule))?;
    // The command zeroes the head of the volume it binds, and nothing else in its call says which volume the caller meant, so an unset serial is refused by the variable's name. The empty word has a line of its own: the probe reads a serial trimmed, and a serial that reads empty would equal it.
    let admitted_serial = reader.text("ADMITTED_SERIAL")?;
    let rule = "the serial of the admitted volume, not empty";
    let empty = admitted_serial.is_empty();
    Reader::held("ADMITTED_SERIAL", &admitted_serial, rule, !empty)?;
    let path = reader.path("WORKLOAD")?;
    let asked = reader.set("SHAPE")?;
    let asked = asked.map(|text| Reader::absolute("SHAPE", text));
    let asked = asked.transpose()?;
    // A volume holds at most the units a locator's start names. More bytes are the bytes variable's refusal, ahead of the shape, whose storage configuration would refuse them in words that are routed to the workload file's variable.
    let ceiling = LOCATOR_START_LIMIT.checked_mul(IO_UNIT as u64);
    let rule = format!("at most {LOCATOR_START_LIMIT} units of {IO_UNIT} bytes");
    let fits = ceiling.is_some_and(|most| base.bytes <= most);
    Reader::held("BYTES", base.bytes, &rule, fits)?;
    let kept = listed(&base.state, &base, false)?;
    let opened = |short: &str, path: &Path| {
        let refused = || Reader::refused(short, &path.display().to_string(), ROUTE);
        kept.opened(path).ok_or_else(refused)
    };
    let (_, manifest_file) = opened("WC_MANIFEST", &base.wc_manifest)?;
    let (file, workload_file) = opened("WORKLOAD", &path)?;
    let asked = asked.map(|at| opened("SHAPE", &at).map(|file| (at, file)));
    let asked = asked.transpose()?;
    let limit_us = clock_us()
        .and_then(|first| first.checked_add(base.limit_s.checked_mul(1_000_000)?))
        .ok_or("the clock")?;
    let bytes = captured(&file)?;
    let named = |error: String| format!("{}: {error}", Reader::name("WORKLOAD"));
    let workload = Workload::parse(&bytes).map_err(named)?;
    let Plan { mut shape, .. } = workload.plan(&base.run, base.bytes, limit_us);
    shape.cpus = Some(cpus);
    // The batch holds the volume's bytes to no member of the workload file, so a volume too small for the shape's metadata is the bytes variable's refusal.
    shape
        .prefix()
        .map_err(|error| match error.starts_with("bytes:") {
            true => format!("{}: {error}", Reader::name("BYTES")),
            false => named(error),
        })?;
    let rule = format!("at most {}, the workload's population", shape.keys);
    Reader::held("FILLS", fills, &rule, fills <= shape.keys)?;
    let guarded = shape.guard().is_ok_and(|guard| guard.is_some());
    let asks = match row {
        Row::Hit => "row hit",
        Row::Fill => "row fill and the word each",
    };
    let rule = format!("with {asks}, a count of bytes whose shape has a warm guard");
    Reader::held("BYTES", base.bytes, &rule, !row.reopens(hits) || guarded)?;
    // A named record enters the shape here: behind the prefix check, which ran on the default's values, and directly ahead of the attach checks.
    let record = asked.as_ref().map(|(at, (file, _))| recorded(file, at));
    shape.record = record.transpose()?;
    dry_checked(&shape, ENGINE_BUDGET, Arena::Cell)?;
    let pattern = Pattern::new(seed, fills, workload.classes(), workload.weights());
    let batch = Batch {
        row,
        pattern: pattern.map_err(named)?,
        hits,
        shape,
        limit_us,
    };
    Ok(Given {
        base,
        admitted_serial,
        batch,
        workload: path,
        kind: workload.kind,
        workload_sha256: sha256_of(&bytes),
        manifest_file,
        workload_file,
        shape_file: asked.map(|(at, (_, read))| (at, read)),
    })
}
