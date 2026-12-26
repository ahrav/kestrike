//! What `measure` is given: the cell's base variables, the row, the seed, the two counts and the workload file, each read and checked ahead of any act on the device.

use std::path::{Path, PathBuf};

use super::super::cell::binding;
use super::super::cell::commands::Var;
use super::super::cell::inputs::{Base, Reader, Workload};
use super::super::cell::measure::{UNSTOPPED, clock_us};
use super::super::cell::owner::{Cpus, ENGINE_BUDGET};
use super::super::cell::pattern::Pattern;
use super::super::cell::phases::Plan;
use super::super::cell::shape::{Arena, dry_checked};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::workload::captured;
use super::kept::{self, Identity, Kept};
use super::record;
use super::requests::{Batch, Row};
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
gets of filled keys that the seed draws, in the same closed loop, then the owner's stop. A fill that the owner does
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
  most a volume of the format holds; with row hit it gives a shape that has a warm
  guard, as the cell's measure command's text states one. KESTRIKE_CELL_STATE is spelled by its components alone:
  a doubled or a last slash and a component . are refused
  KESTRIKE_CELL_ROW          fill or hit
  KESTRIKE_CELL_SEED         a whole number below 2^64
  KESTRIKE_CELL_FILLS        the count of fills: 1 to 16777216, the most keys the cell's pattern holds, and at
                             most the workload's sizes.population_objects
  KESTRIKE_CELL_HITS         the count of hits: 1 to 16777216; row fill sends none and records the number
  KESTRIKE_CELL_WORKLOAD     the workload file, an absolute path: a regular file of kind ebs, its last name no
                             symbolic link. The command takes its object sizes, metadata bytes, weights,
                             population and concurrency.
The manifest and the workload file are each opened ahead of any act, by a walk of the path from the root that
follows at most 40 links: each must stand as a regular file whose last name is no symbolic link, and one that
is absent is refused with exit 2 under its variable. A file whose last name starts with cell-batch. is refused
in any directory. The walk refuses a route that takes, in the state directory, a name the cell keeps there or
a name that starts with cell-batch., by whatever path, link or second mount it reaches that directory. It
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
cell-release and cell-discard), each with its staging name, are also looked up through any link there: an
input that one of them resolves to is refused, as in a directory that folds case the file stored under
another spelling of the name. The names the state directory keeps by a prefix, cell-batch. and the soak
store's, are compared as they are spelled: in a state directory that folds case, an input stored under
another spelling of such a name is not refused, so name a state directory that folds no case.
Behind its admission and ahead of its first removal the command walks both paths again, against the directory
its admission lock holds, and compares devices and inodes: an input whose path is gone, or leads to another
file than the one the first walk opened, is refused there. The second walk reads no byte again. The command
keeps the directory of its admission open to its end, and holds to that directory's device and inode the
directory of each lock it takes behind the admission by the state path's name: the tenure's and the one it
publishes under. Where another directory took the state path behind the admission, the tenure is refused
behind its lock, in the words of the cell's measure command, ahead of the frame's custody mark and of every act
of the run in that directory, the command exits 1, and no record is published there. Two limits
remain: a manifest that is replaced and put back between the two walks is not seen, and a file that another
writer moves into the held directory between the second walk and a removal is not seen.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU, as the cell's measure command reads it.
Exit 0: the batch ran whole, both lines were printed, every teardown step ended, the volume was released inside the
limit and the record cell-batch.<run>.<cycle> was published in the state directory. Exit 1: a refusal or a cut
behind the inputs, with no record published; a publication that fails is said and removes the file it installed
and no other: a file that stood at the record's name ahead of it, or that another writer put there, stays.
Exit 2: this text, with no act on the device. A refusal of the inputs leaves nothing. Behind the state
directory's creation the command takes the directory's lifecycle lock, cell-lifecycle.lock, without waiting, as
the cell's measure command does, and keeps it until its tenure holds the owner lock, or until it has handed the
device back where no tenure does. While a start, a fill, a check, a stop or a measure command of the state
directory holds that lock, the command exits 2 ahead of the owner lock and binds nothing. A refusal of the state
directory, of the admission or of an input walked again against the admitted directory can leave the state
directory made with its lock files and its identity record, and leaves cell-record, cell-samples and the record
of an earlier run of this run and cycle as they stood: the checker then still reads that earlier record. So
does a retirement of that earlier record that is refused ahead of its unlink, as at an entry that is no regular
file. A retirement that fails behind its unlink, at the directory's sync, is the one refusal with exit 2 behind
which the earlier record is gone: the checker then reads none. The gate of the
device kind refuses a workload of another kind than ebs, and a set KESTRIKE_CELL_ENI, with exit 2 in the words and
under the usage text of the cell's measure command.
Behind a driver stop that is unproven the command holds, past its limit, until the stop mark is written in the
state directory, as the cell's measure command does.";

/// The largest count of fills or of hits one batch takes. The cell's pattern holds at most this many keys, which bounds the fills; the hits take the same bound, which bounds the rows a batch holds in memory.
pub(super) const COUNT_MAX: u64 = 1 << 24;

/// The inputs of one run: the cell's base, the batch, the workload file's path, the kind word and the SHA-256 of that file, which the batch's sizes were read from, and the device and inode of the manifest and of the workload file, each from the descriptor that `given` opened the file by. The workload file's bytes were read by that descriptor.
#[derive(Debug, Clone)]
pub(super) struct Given {
    pub(super) base: Base,
    pub(super) batch: Batch,
    pub(super) workload: PathBuf,
    pub(super) kind: String,
    pub(super) workload_sha256: String,
    pub(super) manifest_file: Identity,
    pub(super) workload_file: Identity,
}

/// The fixed names of the state directory at which a step of the run removes or replaces an entry by name, each by the cell's own constant: the cell's record and samples, which the cell's `begun` removes; the identity record of the admission; the stop mark, which a tenure's custody unlinks and installs; the owner file and its scope, which the zeroing, the opens and the clean stop remove and publish; the mappings record of the bind; the handoff directory; and the discard's name, to which the cell's discard moves the mappings record and which it unlinks. The lock file is none of them: the run opens it and removes or replaces no entry there.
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

/// The names that a gate looks up in the state directory for the run of `base`: the name of the run's record and each name of [`ACTED`], and each one's staging name, which a publication at the name writes and renames.
fn acted(base: &Base) -> Vec<String> {
    let record = record::name(&base.run, base.cycle);
    let names = std::iter::once(record.as_str()).chain(ACTED);
    names
        .flat_map(|name| [format!("{name}.tmp"), name.to_owned()])
        .collect()
}

/// What a gate reads of the state directory at `dir` for the run of `base`: the entries a route of an input must not pass, among them what each name of [`acted`] resolves to there, the names at which the command or a step of the cell that it calls removes or replaces an entry. `made` says that the directory must stand. The first gate takes a state directory that is yet to be made as one that keeps nothing, and then refuses an input by the input's own last name alone; the second gate, behind the admission, reads the directory the admission lock holds and is the one that lists it.
///
/// # Errors
///
/// The name of the state directory's variable, the state directory's path as `base` spells it, and the reason of [`kept::Unlisted`]: the bound of [`Kept::read`] that the directory passes, or the kind of the error that kept the directory or an entry of it from being read.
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

/// `held_inputs` walks the paths of the manifest and of the workload file again, against the state directory that the admission lock holds: `held` is the path of the lock's descriptor, by which that directory is listed. The command calls it behind the admission and ahead of its first removal in that directory, so an input is held against the entries of the directory the removals act in, whatever stood at the state path when [`given`] read it.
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
    let rule = "a path that leads to the file the input check opened, by no entry the state directory keeps";
    let manifest = unchanged(&given.base.wc_manifest, manifest);
    Reader::held(
        "WC_MANIFEST",
        given.base.wc_manifest.display(),
        rule,
        manifest,
    )?;
    let workload = unchanged(&given.workload, workload);
    Reader::held("WORKLOAD", given.workload.display(), rule, workload)
}

/// `given` reads the variables through the cell's [`Reader`] and the workload file through [`Workload::parse`]. Of the file it takes the classes, the weights, the population and the concurrency. The state directory is spelled by its components alone, so the cell's checks of its last entry read that entry and not, behind a last slash, the directory a link there names. The manifest and the workload file are each opened by [`Kept::opened`], against the state directory as it stands, and the workload file's bytes are read by the descriptor that walk hands out. The shape holds `cpus` from its plan on: the pair that the command read on its own thread, which runs the owner, ahead of this check. On that pair the shape passes the build's attach checks as the cell's measure command applies them, and row `hit` takes a shape with a warm guard alone, since its second open must read warm.
///
/// # Errors
///
/// The name of the first variable that is missing or refused, with the reason where the workload file gives one or where the volume's bytes hold no payload behind the shape's metadata; the bytes variable's name alone where the volume holds more units than the format's locators name; `device-directory view` with the error's kind where the cell's device directory cannot be read; the refusal of the shape's attach checks; or `the clock` where the monotonic clock gives no limit.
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
    let row = Row::parse(&reader.text("ROW")?).ok_or_else(|| Reader::name("ROW"))?;
    let seed = reader.number("SEED")?;
    let (fills, hits) = (reader.number("FILLS")?, reader.number("HITS")?);
    let rule = format!("1 to {COUNT_MAX}");
    Reader::held("FILLS", fills, &rule, (1..=COUNT_MAX).contains(&fills))?;
    Reader::held("HITS", hits, &rule, (1..=COUNT_MAX).contains(&hits))?;
    let path = reader.path("WORKLOAD")?;
    // A volume holds at most the units a locator's start names. More bytes are the bytes variable's refusal, ahead of the shape, whose storage configuration would refuse them in words that are routed to the workload file's variable.
    let ceiling = LOCATOR_START_LIMIT.checked_mul(IO_UNIT as u64);
    let rule = format!("at most {LOCATOR_START_LIMIT} units of {IO_UNIT} bytes");
    let fits = ceiling.is_some_and(|most| base.bytes <= most);
    Reader::held("BYTES", base.bytes, &rule, fits)?;
    let kept = listed(&base.state, &base, false)?;
    let opened = |short: &str, path: &Path| kept.opened(path).ok_or_else(|| Reader::name(short));
    let (_, manifest_file) = opened("WC_MANIFEST", &base.wc_manifest)?;
    let (file, workload_file) = opened("WORKLOAD", &path)?;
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
    let rule = "with row hit, a count of bytes whose shape has a warm guard";
    Reader::held("BYTES", base.bytes, rule, row == Row::Fill || guarded)?;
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
        batch,
        workload: path,
        kind: workload.kind,
        workload_sha256: sha256_of(&bytes),
        manifest_file,
        workload_file,
    })
}
