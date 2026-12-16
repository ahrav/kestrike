//! What `measure` is given: the cell's base variables, the row, the seed, the two counts and the workload file, each read and checked ahead of any act on the device.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::cell::commands::Var;
use super::super::cell::inputs::{Base, Reader, Workload};
use super::super::cell::measure::{clock_us, collides, regular};
use super::super::cell::pattern::Pattern;
use super::super::cell::phases::Plan;
use super::super::cell::shape::dry_checked;
use super::super::cell::tools::sha256_of;
use super::record;
use super::requests::{Batch, Row};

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
Directly ahead of the first counted request the command prints and flushes
  BATCH {\"row\": .., \"seed\": .., \"count\": .., \"concurrency\": ..}
and directly behind the end of the last counted request
  WORK <eight hexadecimal digits>
a CRC-32C over the counted rows in their order: a fill adds its key and the count of the bytes of its acknowledged
record, a hit its key, the count of the bytes returned and their CRC-32C; each count and key enters as a
little-endian 64-bit number and a hit's CRC-32C as a little-endian 32-bit number. The fills ahead of a row hit's
gets print no line.
The command reads the monotonic clock for KESTRIKE_CELL_LIMIT_S alone and states no time.
Run the ignored case as root in the host's PID namespace:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::batch::measure::measure --nocapture
Required variables:
  KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE, KESTRIKE_CELL_DEVICE, KESTRIKE_CELL_BYTES, KESTRIKE_CELL_STATE,
  KESTRIKE_CELL_LIMIT_S and KESTRIKE_CELL_WC_MANIFEST, each as the cell's measure command reads it, but that
  KESTRIKE_CELL_BYTES is held to no member of the workload file; with row hit it gives a shape that has a warm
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
A manifest or a workload file whose last name starts with cell-batch. is refused in any directory, and so is one
at a name the cell keeps in the state directory, by its resolved path name. A file that is an entry the state
directory keeps is refused under any path name, by device and inode: a hard link of it at a kept name, and the
file reached through a second mount of the state directory, of a directory above it, or of a directory the cell
keeps there. The command reads both again against the directory its admission lock holds, ahead of its first
removal there, and there it looks up the name of the run's record and that name's staging name, the two names
it removes or replaces an entry at: an input that either name resolves to is refused, as in a directory that
folds case the file stored under another spelling of the name. Every other name is compared as it is spelled:
in a state directory that folds case, an input stored under another spelling of a name the cell keeps is not
refused, so name a state directory that folds no case. The command does not see a second mount of a directory
nested below one the cell keeps.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU, as the cell's measure command reads it.
Exit 0: the batch ran whole, both lines were printed, every teardown step ended, the volume was released inside the
limit and the record cell-batch.<run>.<cycle> was published in the state directory. Exit 1: a refusal or a cut
behind the inputs, with no record published; a publication that fails is said and removes the file it installed
and no other: a file that stood at the record's name ahead of it, or that another writer put there, stays.
Exit 2: this text, with no act on the device. A refusal of the inputs leaves nothing. A refusal of the state
directory, of the admission, of an input read again against the admitted directory or of the earlier record's
retirement can leave the state directory made with its lock
file and its identity record, and leaves cell-record, cell-samples and the record of an earlier run of this run and
cycle as they stood: the checker then still reads that earlier record. The gate of the
device kind refuses a workload of another kind than ebs, and a set KESTRIKE_CELL_ENI, with exit 2 in the words and
under the usage text of the cell's measure command.
Behind a driver stop that is unproven the command holds, past its limit, until the stop mark is written in the
state directory, as the cell's measure command does.";

/// The largest count of fills or of hits one batch takes. The cell's pattern holds at most this many keys, which bounds the fills; the hits take the same bound, which bounds the rows a batch holds in memory.
const COUNT_MAX: u64 = 1 << 24;

/// The inputs of one run: the cell's base, the batch, the workload file's path, and the kind word and the SHA-256 of that file, which the batch's sizes were read from.
#[derive(Debug, Clone)]
pub(super) struct Given {
    pub(super) base: Base,
    pub(super) batch: Batch,
    pub(super) workload: PathBuf,
    pub(super) kind: String,
    pub(super) workload_sha256: String,
}

/// Whether `path` collides with a name that the cell keeps in the state directory `state`, or holds a last name that starts as this module's records do, in whatever directory. A path that cannot be walked reads as a collision. The collision is the cell's `collides` over resolved path names, and the records' start is compared byte for byte, so a last name that is no text is refused only where it starts so.
fn named(state: &Path, path: &Path) -> bool {
    let starts = |last: &OsStr| {
        let last = last.as_encoded_bytes();
        last.starts_with(record::PREFIX.as_bytes())
    };
    path.file_name().is_none_or(starts) || collides(state, path).unwrap_or(true)
}

/// Whether the file at `path` is, under another path name, an entry that the state directory keeps. `state` is the state directory's resolved path name, by which [`named`] judges a name, and `listed` the path its entries are read by.
///
/// Each level of `path` is compared by device and inode, the file itself first and then every directory above it. A level that is an entry of the state directory at a name [`named`] refuses is such an entry: a hard link of the file at that name, or a directory the cell keeps there, which the file stands below through a second mount. A level that is the state directory itself makes the rest of `path` a name in it, which [`named`] judges: the file is reached through a second mount of the state directory or of a directory above it. The entries compared are the state directory's own, each read at its name with no link followed, so a second mount of a directory nested below one the cell keeps is not seen.
///
/// A level or an entry whose identity cannot be read reads as such an entry, and so does a state directory that stands and cannot be listed. A level that does not stand is none, and a state directory that is yet to be made holds none.
fn aliased(state: &Path, listed: &Path, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let unread = |error: &std::io::Error| error.kind() != std::io::ErrorKind::NotFound;
    let identity = |meta: &std::fs::Metadata| (meta.dev(), meta.ino());
    let read = std::fs::metadata(listed).and_then(|own| Ok((own, std::fs::read_dir(listed)?)));
    let (own, entries) = match read {
        Ok((own, entries)) => (identity(&own), entries),
        Err(error) => return unread(&error),
    };
    let mut reserved = Vec::new();
    for entry in entries {
        match entry.and_then(|entry| Ok((entry.metadata()?, entry.file_name()))) {
            Ok((meta, name)) if named(state, &state.join(&name)) => reserved.push(identity(&meta)),
            Ok(_) => {}
            Err(error) if unread(&error) => return true,
            Err(_) => {}
        }
    }
    let kept_at = |level: &Path| match std::fs::metadata(level).map(|meta| identity(&meta)) {
        Ok(at) if at == own => {
            let below = path.strip_prefix(level).unwrap_or(Path::new(""));
            !below.as_os_str().is_empty() && named(state, &state.join(below))
        }
        Ok(at) => reserved.contains(&at),
        Err(error) => unread(&error),
    };
    path.ancestors().any(kept_at)
}

/// The state directory's resolved path name. Where its last names are yet to be made, the deepest level of `state` that stands is resolved and the names below it stay as spelled, so a link above a state directory that is yet to be made is resolved as it is for one that stands.
fn resolved(state: &Path) -> PathBuf {
    let stands = state.ancestors().find_map(|level| {
        let real = std::fs::canonicalize(level).ok()?;
        let below = state.strip_prefix(level).ok()?;
        Some(match below.as_os_str().is_empty() {
            true => real,
            false => real.join(below),
        })
    });
    stands.unwrap_or_else(|| state.to_owned())
}

/// Whether the manifest or the workload file at `path` is one the command refuses for the state directory `state`: a path [`named`] refuses, or a file that [`aliased`] finds to be a kept entry under another path name.
fn kept(state: &Path, path: &Path) -> bool {
    let state = resolved(state);
    named(&state, path) || aliased(&state, &state, path)
}

/// Whether `name` resolves, by a lookup in the directory `held`, to the file at `path`, by device and inode. The lookup goes through any link at the name, as the file is read through any link of its path. A directory that folds case, or that joins other spellings of one name, resolves `name` to an entry it lists under another spelling, which the comparison of bytes in [`named`] passes and [`aliased`] so does not hold against the file.
///
/// A name that resolves to no entry is none, and so is a file that does not stand. An identity that cannot be read otherwise reads as the file's.
fn resolved_to(held: &Path, name: &str, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| match std::fs::metadata(path) {
        Ok(meta) => Ok(Some((meta.dev(), meta.ino()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    match (identity(&held.join(name)), identity(path)) {
        (Ok(None), _) | (_, Ok(None)) => false,
        (Ok(entry), Ok(file)) => entry == file,
        _ => true,
    }
}

/// `held_inputs` reads the manifest and the workload file again against the state directory that the admission lock holds: `held` is the path of the lock's descriptor, by which the directory's entries are read, and the directory's present path name judges their names. The command calls it behind the admission and ahead of its first removal in that directory, so an input is compared with the entries of the directory the removals act in, whatever stood at the state path when [`given`] read it.
///
/// Each input is read by [`aliased`], and by [`resolved_to`] against the two names the command itself removes or replaces an entry at: the name of the run's record, which the retirement of an earlier record and the publication act at, and that name's staging name, which the publication unlinks. Both are looked up in the held directory, so an input that the directory stores under another spelling of either name is refused ahead of the retirement.
///
/// # Errors
///
/// The name of the state directory's variable where the held directory's path name does not resolve, and else the name of the variable whose file is a kept entry of the held directory or the file that the record's name or its staging name resolves to there.
pub(super) fn held_inputs(given: &Given, held: &Path) -> Result<(), String> {
    let state = std::fs::canonicalize(held).map_err(|_| Reader::name("STATE"))?;
    let record = record::name(&given.base.run, given.base.cycle);
    let acted = [format!("{record}.tmp"), record];
    let kept = |path: &Path| {
        aliased(&state, held, path) || acted.iter().any(|name| resolved_to(held, name, path))
    };
    Reader::held("WC_MANIFEST", !kept(&given.base.wc_manifest))?;
    Reader::held("WORKLOAD", !kept(&given.workload))
}

/// `given` reads the variables through the cell's [`Reader`] and the workload file through [`Workload::parse`]. Of the file it takes the classes, the weights, the population and the concurrency. The state directory is spelled by its components alone, so the cell's checks of its last entry read that entry and not, behind a last slash, the directory a link there names. The shape passes the build's attach checks as the cell's measure command applies them, and row `hit` takes a shape with a warm guard alone, since its second open must read warm. The shape holds no CPUs: the command reads them on its own thread behind this check.
///
/// # Errors
///
/// The name of the first variable that is missing or refused, with the reason where the workload file gives one or where the volume's bytes hold no payload behind the shape's metadata; `device-directory view` with the error's kind where the cell's device directory cannot be read; the refusal of the shape's attach checks; or `the clock` where the monotonic clock gives no limit.
pub(super) fn given(var: Var<'_>) -> Result<Given, String> {
    let reader = Reader(var);
    let base = reader.base()?;
    let upward = |part| part == std::path::Component::ParentDir;
    Reader::held("STATE", !base.state.components().any(upward))?;
    let spelled: std::path::PathBuf = base.state.components().collect();
    Reader::held("STATE", spelled.as_os_str() == base.state.as_os_str())?;
    let row = Row::parse(&reader.text("ROW")?).ok_or_else(|| Reader::name("ROW"))?;
    let seed = reader.number("SEED")?;
    let (fills, hits) = (reader.number("FILLS")?, reader.number("HITS")?);
    Reader::held("FILLS", (1..=COUNT_MAX).contains(&fills))?;
    Reader::held("HITS", (1..=COUNT_MAX).contains(&hits))?;
    let path = reader.path("WORKLOAD")?;
    Reader::held("WC_MANIFEST", !kept(&base.state, &base.wc_manifest))?;
    Reader::held("WORKLOAD", !kept(&base.state, &path))?;
    let limit_us = clock_us()
        .and_then(|first| first.checked_add(base.limit_s.checked_mul(1_000_000)?))
        .ok_or("the clock")?;
    let bytes = regular(&path).map_err(|_| Reader::name("WORKLOAD"))?;
    let named = |error: String| format!("{}: {error}", Reader::name("WORKLOAD"));
    let workload = Workload::parse(&bytes).map_err(named)?;
    let Plan { shape, .. } = workload.plan(&base.run, base.bytes, limit_us);
    // The batch holds the volume's bytes to no member of the workload file, so a volume too small for the shape's metadata is the bytes variable's refusal.
    shape
        .prefix()
        .map_err(|error| match error.starts_with("bytes:") {
            true => format!("{}: {error}", Reader::name("BYTES")),
            false => named(error),
        })?;
    Reader::held("FILLS", fills <= shape.keys)?;
    let guarded = shape.guard().is_ok_and(|guard| guard.is_some());
    Reader::held("BYTES", row == Row::Fill || guarded)?;
    dry_checked(&shape)?;
    let pattern = Pattern::new(seed, fills, workload.classes(), workload.weights());
    let batch = Batch {
        row,
        pattern: pattern.map_err(named)?,
        fills,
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
    })
}
