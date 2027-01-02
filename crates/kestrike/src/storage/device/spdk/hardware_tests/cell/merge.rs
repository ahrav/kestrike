//! The ignored `merge` case combines the files of one run's units. Each unit corresponds to one `measure` command. A merge whose checks pass publishes `cell-samples` ahead of its `cell-record`, and the record of exit 0 states the merge's success. `cell-samples` contains the common header, one span per phase from the earliest `begin_us` to the latest `end_us`, and all units' rows in `KESTRIKE_CELL_UNITS` order. For each phase, `cell-record` reports `rows`, `hit_bytes` and acknowledged `fill_bytes` per unit and in total.

#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::ops::Range;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde_json::{Map, Value, json};

use super::super::TICK;
use super::binding::{KIND, OwnerLock, serial_admitted, serial_normal};
use super::device::limits;
use super::inputs::{CLASSES, MAX_RECORD, Placed, Reader, SEED_LIMIT, node_name, placed};
use super::measure::{PATTERN_BYTES, settled, share_ppm, state_rule, tagged};
use super::owner::{CHUNK_LEN, ENGINE_BUDGET, FORM, Overlap};
use super::phases::PHASES;
use super::record::{IDENTITY, RECORD, SAMPLES};
use super::samples::{FILE_LIMIT, LINE_LIMIT, header_line};
use super::shape::{Arena, DRY_BACKING, Values, arena_pages, budgeted, granted};
use super::state;
use super::tape::Header;
use super::tools::{Printed, built, sha256_of};
use crate::storage::geometry::OBJECT_LIMIT;
use crate::storage::os::HugepageSize;
use crate::storage::warm_cycle::read_arrays;
use crate::storage::{EngineBudget, IO_UNIT, MAX_CPUS, MAX_READ_AHEAD};

pub(crate) const USAGE: &str = "\
merge: the samples of N measure units of one run, merged into one samples file and one record of the run.
A unit is one measure command of the N, each on a device, a state directory and an owner CPU of its own and
stepped by its starter through KESTRIKE_CELL_STEP. Run the command behind the units, as the user that owns
the run's directory, as the ignored case or as the measure binary's subcommand:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::merge::merge --nocapture
  <binary> merge
Required variables:
  KESTRIKE_CELL_STATE          the run's directory, an absolute path whose last name is no symbolic link, with
                               or without a trailing / or /.: mode 0700, owned by the command's user,
                               outside /run, none of the units' directories by device and inode, holding
                               no cell-identity, which every unit's directory holds, and no cell-record
                               but a merge's; each missing level is made with mode 0700.
                               A state directory at, inside or holding the device directory
                               /var/lib/kestrike-cell is refused, by its spelling or by its resolved path,
                               or by its device and inode where a bind mount gives one directory two names,
                               as is one at or inside a staging name /var/lib/.kestrike-cell.staging.<pid>,
                               and the merge refuses such a KESTRIKE_CELL_STATE ahead of any act. These
                               checks read the two directories and their ancestors alone: a mount of the
                               device directory below the state directory is read by none of them, and the
                               host's layout must not make one. Where a check cannot read the device
                               directory or /var/lib, for a cause other than an absent entry, the merge
                               exits 2 (`device-directory view <kind>`).
  KESTRIKE_CELL_UNITS          the units' state directories, 1 to 64 absolute paths joined by ':', each once,
                               no two of them one directory by device and inode, and each with a last name
                               that is no symbolic link, with or without a trailing / or /.; a unit's
                               directory at, inside or holding the device directory, or at or inside such a
                               staging name, is refused by the same checks ahead of any act, and a unit's
                               path that these checks cannot read goes on to the unit's own rules below
Optional:
  KESTRIKE_CELL_GENERATOR_PPM  the bound on each unit's generator share in parts per million, 1 to 1000000;
                               250000 where unset
The merge first removes every cell-record and cell-samples that stands in the run's directory, with the
staging file an interrupted merge left beside each, behind a check
that both are regular files or absent. Where the merge reaches that removal and an entry stands at either name with
.PID.aside behind it, PID being the
merge's process number, the merge is refused with exit 2 ahead of it and the entry is named. The merge holds the run's
owner lock by then. An earlier merge of this number can have left the entry: by an end behind the rename to that
name and ahead of the unlink there, by an unlink there that failed, or by a failed return of another's entry. It
can be another writer's only file. Leave it where it is until you know who wrote it and
that nobody uses it: neither what it holds nor that no process has it open shows that. Where it has to go out of the
way, move it to a name of its own while no writer of the directory runs. Then run
the merge again. The two files are published one behind the other: a merge that ends
between them leaves a cell-samples with no cell-record, which the next merge removes. A cell-record that stands
in the run's directory is a merge's where it is one line of the form the merge writes, a JSON object of the
merge's twenty-four keys, and of volume_rates beside them where its units state the rates of their volumes,
in at most 1048576 bytes, of the merge's form, whose compared keys other than form and volume_rates
are null
where units lists no unit and, where it lists one, of the type and the form the merge admits in a unit's record: a
run of 1 to 64 letters, digits, ., _ or -, a kind of 1 to 32 lowercase letters, digits or -, a class of baseline,
noise, characterization or candidate, a seed under 16777216, a commit of 40 lowercase hexadecimal digits, a
workload_sha256, an executable_sha256 and a tools_sha256 of 64, a clock of scripted, segment or
segment-untrusted, a compare of whole or
edges, with edges beside the class characterization alone, a pool_bytes of null beside whole and of a count
above 0 beside edges, a concurrency and a fills_in_flight above 0, a volume_rates, where the record holds one,
of an operations and a bytes_per_s above 0, a journal of closed or open, beside open a
store of memory, a journal_opening and journal_phases for the phases that ran, beside closed none of the three,
bodies of the word whole alone or of the word fragments beside the edges compare with the members the rules
below admit, bounds of the words one count or of a gets above 0 and the fills of fills_in_flight beside the
class characterization, a recovery_share of null, which reads as not stated, or of bytes, an interval and
owners above 0 with at most 128 owners, and a shape that is
null where unit 1's
shape_sha256 is null and otherwise one whose sha256 is that digest and whose members the rules below admit, whose
units are at most 64 objects of the thirteen members the record lists for a unit, of their types, each with a
state that is an absolute path with no .. component, no : or NUL, no other unit's path and, where the unit's
directory stands, no directory that is the run's by device and inode, a
samples_sha256 of 64 lowercase hexadecimal digits, a shape_sha256 of null or 64, cpus of an owner, a recovery
count and, where the record states them, a node, an arena_node and a storage_node that the rules below admit,
a serial and a namespace that the rules below admit in an identity, a generator
that the rules below admit under the record's bound_ppm and, in unit 1 and where phases stand in every unit,
under the record's compare, and hugepages of null or of an arena, a share and a
free count that the rules below admit beside no shape and, beside a shape, in unit 1 and where phases stand in
every unit, an arena of the pages the shape's pools take; units that, where phases stand, hold no device or owner
CPU in common under the rule below read under the record's kind, a shape_sha256 exactly where shape is not null,
and hugepages in every unit or in none, of one share, whose shares sum to at most the largest free count; whose
phases are none beside exit 1, or, where units
lists a unit, the five phases in order, each an object of the members the record states for a phase with one
entry for each unit, a begin_us at or after the end_us of the phase ahead, each entry's begin_us at or before its end_us,
each entry's hit_bytes and fill_bytes as its rows count them in a samples file, where each row adds 1 to
536870912 bytes to hit_bytes or to fill_bytes or adds to neither, hit_bytes of 0 in
each load and refill entry, rows of 1 or more and fill_bytes of at least its rows in each load entry and the rows
and fill_bytes of unit 1's, rows whose sum over the phases takes at most 8 GiB in lines of the shortest row's
24 bytes,
and for each saturation entry the hit_bytes of its unit's generator and a span from begin_us to end_us of
that generator's span_us, and under the edges compare compared_bytes of at most 1073741824 for each of the
entry's rows,
the entries' earliest begin_us and latest end_us, for restart and refill a command_us from that begin_us to the
entries' earliest end_us and for load, steady and saturation a command_us of null, and the entries' sums of rows,
hit_bytes and fill_bytes within 64 bits, whose bound_ppm is 1 to 1000000 and refusal null or a text the merge
writes at the step its units and phases name: beside phases, failure notes alone, each cell-samples: or
cell-record: with a kind, standard output: with a kind, or cell-samples: or cell-record: its removal failed:
with a kind, or cell-samples: or cell-record: another writer's entry stays: with the kind Other, or cell-record: its
rewrite failed: with a kind, joined by '; ', where a kind is a name of letters
and digits that opens with a capital, as an io::ErrorKind is named; beside units and no phase, the refusal of
the one-device and owner CPU rule over the listed units read under the record's kind or read as volumes, since
the merge reads every unit as a volume where any listed unit is of a volume kind; where that rule under the
record's kind passes them, a refusal of a later check that names a listed unit's state where it names a unit
(a compared key,
bytes, hugepages, a load, the step rule, the merged file's limit or a sum past 64 bits; a load and a step refusal
are read by their opening alone, since their figures stand in no such record), either one followed by such
notes; and beside no unit, any text that is not empty; and whose exit is 0 where units lists a unit, with no
refusal and a samples_sha256 of 64 lowercase
hexadecimal digits, or 1 with a refusal and a samples_sha256 of null; with any other cell-record the run's
directory is refused and
nothing in it is removed. The merge reads a cell-record's executable_sha256 of 64 hexadecimal digits ahead of
every rule above, and holds a cell-record that lists a unit to the bounds and rules of the build that runs the
merge: where that executable_sha256 is not that build's digest, or the merge's read of its own
executable fails, the run's directory is refused with a text that names both digests, or the failure, and
nothing in it is removed. A merge by the executable that the record names clears both files by their names as well,
as a removal by hand does. So ahead of either, the operator makes sure that one earlier merge wrote both files and
that nobody uses them: a refusal
that names another writer's entry at cell-samples says that it did not. A cell-record whose refusal says that another writer's entry
stays at cell-samples refuses the run's directory as well while an entry stands there, and nothing in it is
removed: once that file has gone to its writer, the next merge goes on. The merge writes no cell-record above that length: a run whose record would pass it
is refused with a record that states no unit, and where that record would pass it too, with one whose refusal
states the limit in the place of its causes.
The merge tells an earlier merge's files from a unit's by that record alone. It holds the owner lock of
the run's directory, under which it checks for cell-identity and the cell-record again ahead of the first
removal, and of each unit
whose cell-record stands, and reads each unit's cell-record, cell-identity and cell-samples
once each, through one descriptor. A unit's samples file holds the header its record names and the five phases in
order, and the units' files and the merged file stand in memory together: at most about 16 GiB.
It refuses, naming the unit: a unit's directory that is no directory of mode 0700 owned by the command's user
or whose owner lock is held; a record whose executable_sha256 is not the SHA-256 of the executable that runs
the merge; a record, identity or samples file
that is missing, of another form or not the form the measure command writes: a record and an identity hold each
key the measure command writes, of the JSON type it writes, and no other key; a record whose exit is not 0, or
is 0 beside a cut, teardown, unstopped, release, judge, limit or unsynced mark, with no kernel_read, or beside a
hit counted under gets_reported_from_draining; an executable_sha256, tools_sha256 or samples_sha256 that is not
64 lowercase hexadecimal digits, or a wc_manifest_sha256 that is not, or a targets_sha256 that is neither that
nor null; a seed of 16777216 or more; a shape with a read_ops or a metadata_commands of 0, read and receive pools
whose counts pass 32 bits, pools whose records take more than 268435456 bytes or whose backing takes more than
34359738368 bytes, the input check's two byte bounds, a read_ops whose read records, ready set and waiting set
take more than the 268435456 bytes of an attach's budget, a
table_depth below 8 or above the 192 commands that the driver's default I/O queue of 256 entries holds,
read_commands of 0, read_commands, metadata_commands and the rig's 2 reservation commands that together reach
table_depth, a read_ahead above the build's limit, a buffer_bytes that is no power of two from 8192 to
2097152, or a write_join stated as 0, no multiple of 4096, or above buffer_bytes or 262144; a samples file longer
than 8 GiB; a
samples file whose SHA-256 is not its record's samples_sha256, or that lacks its record's header or the five
phases in order, or holds a line above 4096 bytes, a get under load or refill, a fill under load that is not
acknowledged, a load with no fill or a row of more than 536870912 bytes, the object limit; a generator of null,
one whose
share_ppm is not the quotient of its other members or whose span_us and hit_bytes are not the saturation's in
the unit's samples file, one whose hit_bytes is the largest 64-bit count, or is above 0 beside compared_bytes of
0, or is 0 beside compared_bytes above 0 under the whole compare, one whose compared_bytes stand below its
hit_bytes under the whole compare, or, under the edges compare, below 128 bytes for each hit of its samples'
saturation or above 1073741824 bytes for each get of that saturation that ended hit, error or mismatched, or a
share_ppm at or above the bound; a clock other than scripted, segment or
segment-untrusted, a compare other than whole or
edges, the edges compare or the clock segment-untrusted beside a class other than characterization, a
pool_bytes beside the whole compare or none beside edges, a concurrency or a fills_in_flight of 0, a
recovery_share of null, of bytes, an interval or owners of 0, or of more than 128 owners, a
volume_rates with a rate of 0 or of null, a volume_rates beside no shape_scope or a shape_scope beside no
volume_rates, which a run writes together where it states the rates of its volume and not at all where it
states none, a
clock_cause beside another clock than segment-untrusted or none beside it, a journal other than closed or open,
opens other than the three of load, restart and refill, each cold or warm; beside an open journal: the scripted
clock, which the measure command refuses beside it; a journal_opening whose region_blocks are none of the
plan's 259, 263 and each fourth count up to 65539, whose share reads 0, whose pass states a pace or a run of 0,
or whose share's bytes and interval are not those of the unit's
recovery_share; a phase whose drain reads other than whole, whose staged fill bytes
stand below its acknowledged ones, whose records are not the acknowledged fills of its samples or whose
acknowledged bytes stand below those fills' body bytes; and, in a class other than characterization, a restart
that opened other than warm;
bodies that are neither the word whole alone nor, beside the edges compare, the word fragments with a
buffer_bytes of 8384 or more, an arena_bytes of a buffer or more, a turn_fragments of 1 or more, a
turn_copy_bytes of 8192 or more, and either a pace_us and a gap_ns of 0 with a begins of at the offer, every
fragment ready and an arrival of in the turn, or a pace_us of 1 to 1000000 and a gap_ns of 1 or more within it
with a begins of when the last fragment landed and an arrival of paced, a diagnostic; a fragments member beside
whole bodies or none beside fragments,
phases other than the five in order, which a unit that ended
behind its saturation states, or the five phases beside no restart or refill key of
gets_reported_from_draining or payload_writes; an owner CPU at or past the driver's
lcore bound or a recovery count of 0 or of 1024, the CPU set's capacity, or more; an arena_node or a
storage_node other than the memory node its cpus state, which reads 0 where they state none; hugepages with an
arena of 0,
above the unit's share or above 16384 pages, the 32 GiB that the measure command's pools may take, a share
above its free count, or, beside a shape, an arena other than the pages of 2 MiB that the shape's pools take,
rounded up; an identity whose serial the build's rule refuses or whose namespace is not letters and
digits alone. The serial's rule in a build of the commit that holds this file: 1 to 20 printable ASCII
characters with no space and no =, or a volume ID (vol or vol- and hexadecimal digits). In a build of the start
commit, whose measure command has the EBS kind alone: a volume ID. A build of the start commit refuses any
stated write_join. Each bound and rule above is the one of the
build that runs the merge, the bytes of the read records, the read_ahead limit and the serial's rule among
them, and the merge takes a unit of that executable alone: a run's units are merged by the executable that
measured them. It also refuses:
a run where the merge's read of its own executable fails, where no cell-record that lists a unit stands in the
run's directory;
units that differ in form, run,
cycle, kind, class, seed, commit, executable_sha256, tools_sha256, workload_sha256 or the members of shape,
in volume_rates, the two rates a run states of its volume, a unit that states them beside one that states
none among them, in clock, compare, pool_bytes, concurrency, fills_in_flight, journal, journal_opening, bodies, bounds or
recovery_share, where a unit that states no bounds, having run its serving phases under the workload's one
count, differs from one that states them, and where a unit's record that holds no recovery_share reads as not
stated and a recovery_share of null is refused,
or whose identities differ in bytes;
units whose loads differ in rows or in filled bytes, which one seed and one workload make alike; two
units of one
device (a namespace in common, or a serial in common: the same text, or, where any unit of the run is of the
kind ebs or hdd, a volume ID read alike with and without its -) or of one owner CPU
(cpus.owner), which it refuses behind every unit's record and identity and ahead of every samples file's read,
with a record that lists the units; hugepages set in one unit and not
another, shares that differ, or shares that sum past the most free pages a unit read; units not in step, where
one unit begins a phase before another unit ended the phase ahead of it; and a merged file that would pass
8 GiB.
The merged cell-samples holds the units' common header, each phase once with the earliest begin_us, for restart
and refill the least command_us, and the latest end_us, and each unit's rows in the order of KESTRIKE_CELL_UNITS.
The run's cell-record holds the compared keys, shape as unit 1 read it and volume_rates where the units
state one; each unit's state, serial, namespace,
cpus, samples_sha256, shape_sha256, generator, hugepages, clock_cause, shape_selected, shape_run, shape_product
and, under opens, the word cold or warm of its load's, its restart's and its refill's open, so a restart that
came back cold reads restart cold there (a unit's store, journal_opening and journal_phases stay in the unit's
cell-record); for each
phase and
unit begin_us, end_us, rows,
hit_bytes (gets that hit) and
fill_bytes (fills acknowledged), with their sums; bound_ppm; the merged file's samples_sha256; refusal; and exit.
It holds no serving: the merge reads a unit's serving for its form alone and writes none, so a merged record
without it says nothing of the owner that ran, and each unit's own cell-record shows which owner did.
It holds no shape_scope either: a unit's shape_selected, shape_run and shape_product cover that unit's attach
alone, as the cell-record of a unit that states its volume's rates says under shape_scope.
The merge reads no boot and no device: the operator hands it the directories of one run and keeps them stable
from the units' runs to the merge, and the merge holds no defence against a directory replaced in between. Every
unit ran on one host in one boot and read one monotonic clock; the operator holds the units to that, and the
merge compares their readings as they stand. No
judge runs on the merged file.
Exit 0: the merged cell-samples and the run's cell-record of exit 0 stand and RECORD is printed. Exit 1: a
refusal, a write that failed or a print of RECORD that failed; the cell-record that stands reads exit 1 with
its refusal and a samples_sha256 of null, and no cell-samples stands, but for three cases stated below: a
record that can be neither written again nor removed, which may read exit 0 or be absent, a samples file
whose removal fails, and an entry of another writer at either name. Behind a
record's write that failed, or
a print of RECORD that failed, the merge writes the record again
with exit 1, or removes it, before it removes the samples
file. It removes the samples file only where no record can name it: behind the record of exit 1, written and
synced, or behind the removal of its own record, synced as well. Behind another file at the record's name, which can
be a copy of that record, and behind a write and a removal of the record that both failed, a failed sync among the
causes, the removal of the samples file is skipped. Standard error says so where the merge had asked for a write of
a record that states that file's digest, and says nothing of it elsewhere. The record written again holds the
refusal the first one
held, then the failure, or the limit in the
place of both where its causes are left out; a removal that
fails is named on standard error and, where RECORD is printed and states its causes, in the printed refusal,
and its file may stand. A removal renames the entry to its name with .PID.aside behind it, PID being the merge's
process number, and unlinks it there: where that unlink fails, or the merge is killed ahead of it, the file
can stay at that name, where it refuses a later merge of the same process number until it has gone from there.
The merge removes a record and a samples file only as the files it wrote, by device and
inode: an entry of another writer that it finds at either name stays there, whatever its bytes, and is named
in the same two places, and a sync of the directory that fails beside it is named there as a failed removal.
An entry that stands at a name whose writes handed the merge no file is one whose writer it cannot tell: the merge
leaves it and names it as a removal that failed with
AlreadyExists. Behind its removal of the samples file the merge lets that file go where its count of links
reads zero, and keeps it where the count does not read. An entry that it finds at the name once that file is
gone is another writer's, stays, and is named in the same way.
Ahead of each write of the record behind the first the merge looks at the name in the same way, where an
earlier write handed it a file; where none did, it has nothing to compare an entry with, takes no look and
writes over a regular file at the name. Where a write
of the record, that look or the record's removal finds such an entry, the merge writes no record again and
skips the removal of its samples file, and the entry stands in the place of the merge's record; where that look fails, the
merge writes no record again either, and names the look's failure on standard error as a rewrite that failed.
An entry of another writer at cell-record.tmp refuses a write of the record as well, with AlreadyExists. At the
first write the merge tries to retire its record and, where that succeeds, to remove its samples file, and the
printed refusal alone names that entry, as cell-record:
AlreadyExists. At the write that follows a failed print or a failed first write it writes no record again, tries the
same two removals in the same order, and names the refusal on standard error as a rewrite that failed. At the one
write more that follows where cell-samples could not be cleared, the merge names it there as well, and the record
of exit 1 and the entry at cell-samples stay.
Where its write of
the samples file found one, the record reads exit 1 with cell-samples and the error's kind in its refusal.
The merge removes and writes over no file that it has seen to be another writer's. That is no guard against a
writer that moves between the look and the act: an entry that takes the name between the comparison and the
removal, or between the look and the write, is not seen. The merge holds the run's owner lock until it ends,
and the cell's own commands take that lock, so such a writer is a process that does not.
A failed print skips that retraction in one case: the record to print reads exit 1
and the stored cell-record holds, byte for byte, the line the merge prepared last. In every other
case, a record to print of exit 0, a stored file of another line and a failed read among them, the merge
tries the retraction above. The lines of an exit 1
on standard error are written behind the release of the run's lock, with the record and the samples file as they
then stay. Where
the record was
written again and the samples file's removal then fails, the merge writes the record once more with that
refusal. Where the failed record can be neither written again nor removed, it stands as the failed write or
the failed print left it, a record of exit 0 among the cases, or is absent, where no write of it landed or
its removal failed behind the unlink; the removal of the samples file is skipped, and the
command ends with exit 1 and names the record's failed removal on standard error. Exit 2: this text, for a
standard output that is not open for writing, which the merge checks ahead of its variables and every directory, a
variable, the run's directory, a unit's directory whose device and inode are unread for another reason than a
missing directory, two units of one directory, the run's owner lock, an entry at a name aside or the removal of an
earlier file. A
standard output that is closed when the merge starts reaches the merge as /dev/null, which the Rust runtime
opens in the place of a closed standard descriptor: the merge prints RECORD there, as under >/dev/null.";

const UNITS_MAX: usize = 64;
pub(crate) const BOUND_PPM: u64 = 250_000;
pub(crate) const COMPARED: [&str; 21] = [
    "form",
    "run",
    "cycle",
    "kind",
    "class",
    "seed",
    "commit",
    "executable_sha256",
    "tools_sha256",
    "workload_sha256",
    "volume_rates",
    "shape",
    "clock",
    "compare",
    "pool_bytes",
    "concurrency",
    "fills_in_flight",
    "journal",
    "bodies",
    "bounds",
    "recovery_share",
];
const PHASE_LINES_MAX: u64 = 2 * 96;
const LOAD: usize = 0;
const SATURATION: usize = 2;
pub(crate) const ARENA_PAGES_MAX: u64 = (DRY_BACKING / HugepageSize::TwoMiB.bytes()) as u64;
pub(crate) const ROW_BYTES_MAX: u64 = if MAX_RECORD < OBJECT_LIMIT {
    MAX_RECORD
} else {
    OBJECT_LIMIT
};
const VOLUME_KINDS: [&str; 2] = [KIND, "hdd"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) state: PathBuf,
    pub(crate) units: Vec<PathBuf>,
    pub(crate) bound_ppm: u64,
}

/// `given` reads the merge's variables and places each directory against the cell's device directory through `inputs::placed`.
pub(crate) fn given(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Given, String> {
    given_by(var, &placed)
}

fn plain(path: &Path) -> bool {
    !path.components().any(|part| part == Component::ParentDir)
}

fn unit_path(path: &Path) -> bool {
    path.is_absolute() && plain(path)
}

fn listable(unit: &str) -> bool {
    !unit.contains([':', '\0']) && unit_path(Path::new(unit))
}

/// `counted` accepts byte totals achievable with `rows` rows: each row adds from 1 to `ROW_BYTES_MAX` bytes to
/// `hit_bytes` or to `fill_bytes`, or adds to neither.
fn counted(rows: u64, hit_bytes: u64, fill_bytes: u64) -> bool {
    let least = |bytes: u64| bytes.div_ceil(ROW_BYTES_MAX);
    least(hit_bytes)
        .checked_add(least(fill_bytes))
        .is_some_and(|least| least <= rows)
}

pub(crate) const ROW_LINE_MIN: u64 = "[0,0,0,\"get\",0,1,\"hit\"]\n".len() as u64;

/// `given_by` reads `KESTRIKE_CELL_STATE` through `Reader::state`, so a run directory that `placed` classifies as `Overlap::Overlapping` or `Overlap::StateUnread` returns the error of `Reader::misplaced`. `Overlap::DeviceUnread(kind)` for the run directory returns `Err(format!("device-directory view {kind:?}"))`. A unit that `placed` classifies as `Overlap::Overlapping` or `Overlap::DeviceUnread` returns the error of `Reader::held("UNITS", ..)`, which holds the variable's value and the units' rule. A unit classified `Overlap::Apart` or `Overlap::StateUnread` stays listed, and `prepared`, the entry rule and `read_units` then read it by its number.
pub(crate) fn given_by(
    var: &dyn Fn(&str) -> Option<OsString>,
    placed: Placed<'_>,
) -> Result<Given, String> {
    let reader = Reader(var);
    let state = match reader.state(placed)? {
        (state, None) => state,
        (_, Some(kind)) => return Err(format!("device-directory view {kind:?}")),
    };
    let rule = "the run's directory is a path with no .. component";
    Reader::held("STATE", state.display(), rule, plain(&state))?;
    let text = reader.text("UNITS")?;
    let units: Vec<String> = text.split(':').map(str::to_owned).collect();
    let mut seen = HashSet::new();
    let apart = |unit: &Path| matches!(placed(unit), Overlap::Apart | Overlap::StateUnread(_));
    let once = |unit: &String| {
        listable(unit) && seen.insert(PathBuf::from(unit)) && apart(Path::new(unit))
    };
    let listed = (1..=UNITS_MAX).contains(&units.len()) && units.iter().all(once);
    let rule = format!(
        "1 to {UNITS_MAX} absolute paths with no .. component joined by ':', each once and none at, inside or holding the device directory"
    );
    Reader::held("UNITS", &text, &rule, listed)?;
    let units = units.into_iter().map(PathBuf::from).collect();
    let bound_ppm = match reader.set("GENERATOR_PPM")? {
        Some(_) => reader.number("GENERATOR_PPM")?,
        None => BOUND_PPM,
    };
    let inside = (1..=1_000_000).contains(&bound_ppm);
    Reader::held("GENERATOR_PPM", bound_ppm, "1 to 1000000", inside)?;
    Ok(Given {
        state,
        units,
        bound_ppm,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) begin_us: u64,
    pub(crate) command_us: Option<u64>,
    pub(crate) end_us: u64,
    pub(crate) rows: u64,
    pub(crate) hit_bytes: u64,
    pub(crate) fill_bytes: u64,
    hits: u64,
    read_gets: u64,
    pub(crate) fills: u64,
    lines: Range<usize>,
}

fn number(text: &str) -> Option<u64> {
    let canonical = text == "0" || !text.starts_with('0');
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    (canonical && digits).then(|| text.parse().ok()).flatten()
}

fn quoted(text: &str) -> Option<&str> {
    text.strip_prefix('"')?.strip_suffix('"')
}

fn row(line: &str) -> Option<(&str, &str, u64)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let mut split = inner.split(',');
    let mut fields = [""; 7];
    for field in &mut fields {
        *field = split.next()?;
    }
    if split.next().is_some() {
        return None;
    }
    let [intended, start, end, op, key, bytes, outcome] = fields;
    [intended, start, end, key]
        .into_iter()
        .try_for_each(|field| number(field).map(drop))?;
    let (op, outcome, bytes) = (quoted(op)?, quoted(outcome)?, number(bytes)?);
    let known = match op {
        "get" => matches!(outcome, "hit" | "miss" | "refused" | "error" | "mismatched"),
        "fill" => matches!(outcome, "acked" | "refused" | "error"),
        _ => false,
    };
    (known && bytes > 0).then_some((op, outcome, bytes))
}

fn opening(line: &str, phase: &str) -> Option<(u64, Option<u64>)> {
    let head = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
    let rest = line.strip_prefix(head.as_str())?.strip_suffix('}')?;
    match commanded(phase) {
        true => {
            let (begin, command) = rest.split_once(",\"command_us\":")?;
            Some((number(begin)?, Some(number(command)?)))
        }
        false => Some((number(rest)?, None)),
    }
}

fn commanded(phase: &str) -> bool {
    matches!(phase, "restart" | "refill")
}

fn closing(line: &str, phase: &str) -> Option<u64> {
    let head = format!("{{\"phase\":\"{phase}\",\"end_us\":");
    number(line.strip_prefix(head.as_str())?.strip_suffix('}')?)
}

struct Lines<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Lines<'t> {
    fn next(&mut self) -> Option<(usize, &'t str)> {
        let rest = self.text.get(self.at..)?;
        let end = rest.find('\n').filter(|&end| end <= LINE_LIMIT)?;
        let line = (self.at, &rest[..end]);
        self.at += end + 1;
        Some(line)
    }
}

pub(crate) fn parts(text: &str, header: &str) -> Result<Vec<Part>, String> {
    let mut lines = Lines { text, at: 0 };
    if lines.next().map(|(_, line)| line) != Some(header) {
        return Err("the samples file lacks its record's header".to_owned());
    }
    let mut parts = Vec::with_capacity(PHASES.len());
    for phase in PHASES {
        let unread = || format!("the samples file holds no whole {phase} in its place");
        let (_, line) = lines.next().ok_or_else(unread)?;
        let (begin_us, command_us) = opening(line, phase).ok_or_else(unread)?;
        let (from, mut rows, mut hit_bytes, mut fill_bytes) = (lines.at, 0u64, 0u64, 0u64);
        let (mut hits, mut read_gets, mut fills) = (0u64, 0u64, 0u64);
        let (until, end_us) = loop {
            let (at, line) = lines.next().ok_or_else(unread)?;
            let Some((op, outcome, bytes)) = row(line) else {
                break (at, closing(line, phase).ok_or_else(unread)?);
            };
            if op == "get" && matches!(phase, "load" | "refill") {
                return Err(format!("the samples file holds a get under {phase}"));
            }
            if phase == "load" && outcome != "acked" {
                return Err(
                    "the samples file holds a fill under load that is not acknowledged".to_owned(),
                );
            }
            if bytes > ROW_BYTES_MAX {
                return Err(format!(
                    "the samples file holds a row of {bytes} bytes, above the largest object's {ROW_BYTES_MAX}"
                ));
            }
            let summed = |sum: u64| {
                sum.checked_add(bytes)
                    .ok_or("the samples file's bytes pass u64")
            };
            match (op, outcome) {
                ("get", "hit") => {
                    hit_bytes = summed(hit_bytes)?;
                    hits += 1;
                    read_gets += 1;
                }
                ("get", "error" | "mismatched") => read_gets += 1,
                ("fill", "acked") => (fill_bytes, fills) = (summed(fill_bytes)?, fills + 1),
                _ => {}
            }
            rows += 1;
        };
        if !(begin_us <= command_us.unwrap_or(begin_us) && command_us.unwrap_or(begin_us) <= end_us)
        {
            return Err(format!("the samples file's {phase} closes before it opens"));
        }
        parts.push(Part {
            begin_us,
            command_us,
            end_us,
            rows,
            hit_bytes,
            fill_bytes,
            hits,
            read_gets,
            fills,
            lines: from..until,
        });
    }
    match lines.at == text.len() {
        true => Ok(parts),
        false => Err("the samples file holds bytes behind the refill".to_owned()),
    }
}

pub(crate) struct Unit {
    pub(crate) listed: Listed,
    pub(crate) bytes: u64,
    pub(crate) hugepages: Option<(u64, u64)>,
    pub(crate) parts: Vec<Part>,
    text: String,
}

#[derive(Debug)]
pub(crate) struct Listed {
    pub(crate) dir: PathBuf,
    pub(crate) record: Value,
    serial: String,
    namespace: String,
}

fn written(bytes: Option<Vec<u8>>, name: &str) -> Result<Value, String> {
    let bytes = bytes.ok_or_else(|| format!("no {name}"))?;
    let other = || format!("{name} is not of the form the measure command writes");
    let text = String::from_utf8(bytes).map_err(|_| other())?;
    let value: Value =
        serde_json::from_str(text.strip_suffix('\n').ok_or_else(other)?).map_err(|_| other())?;
    match value.is_object() && format!("{value}\n") == text {
        true => Ok(value),
        false => Err(other()),
    }
}

fn unitless(mut record: Value) -> Value {
    let added = ["clock", "compare", "journal"];
    let empty = record["units"].as_array().is_some_and(Vec::is_empty);
    let Some(fields) = record.as_object_mut().filter(|_| empty) else {
        return record;
    };
    if added.iter().all(|key| !fields.contains_key(*key)) {
        for key in added {
            fields.insert(key.to_owned(), Value::Null);
        }
    }
    fields.entry("pool_bytes").or_insert(Value::Null);
    fields.entry("concurrency").or_insert(Value::Null);
    fields.entry("fills_in_flight").or_insert(Value::Null);
    fields.entry("bodies").or_insert(Value::Null);
    fields.entry("bounds").or_insert(Value::Null);
    fields.entry("recovery_share").or_insert(Value::Null);
    record
}

fn of_form(value: Value, name: &str) -> Result<Value, String> {
    match value["form"].as_u64() {
        Some(FORM) => Ok(value),
        _ => Err(format!("{name} is of another form")),
    }
}

fn canonical(bytes: Option<Vec<u8>>, name: &str) -> Result<Value, String> {
    of_form(written(bytes, name)?, name)
}

/// `read_text` returns `Ok(None)` for a missing file and `Err` for a file larger than `state::TEXT_LIMIT` bytes.
fn read_text(dir: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let read = state::read_bounded(dir, name, state::TEXT_LIMIT);
    let read = read.map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let longer = |bytes: &Vec<u8>| bytes.len() > state::TEXT_LIMIT;
    match read.as_ref().is_some_and(longer) {
        true => Err(format!("{name} is longer than {} bytes", state::TEXT_LIMIT)),
        false => Ok(read),
    }
}

fn read_json(dir: &Path, name: &str) -> Result<Value, String> {
    canonical(read_text(dir, name)?, name)
}

fn opened(dir: &Path) -> Result<(File, u64), String> {
    let failed = |error: io::Error| format!("{SAMPLES}: {:?}", error.kind());
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(SAMPLES))
        .map_err(failed)?;
    let meta = file.metadata().map_err(failed)?;
    match meta.is_file() {
        true => Ok((file, meta.len())),
        false => Err(format!("{SAMPLES} is no regular file")),
    }
}

/// [`head`] collects the per-unit values the merge uses from the record and identity.
struct Figures {
    header: String,
    owner: u64,
    bytes: u64,
    hugepages: Option<(u64, u64)>,
    span_us: u64,
    hit_bytes: u64,
    edges_read: Option<u64>,
    journal: Vec<(u64, u64)>,
}

struct Head {
    listed: Listed,
    figures: Figures,
    file: File,
    len: u64,
}

/// With `deserialize_with = "stated"` alone, the derive rejects a missing key; `stated` maps an explicit `null` to `None`.
fn stated<'de, D, T>(source: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(source)
}

/// With `default` and `deserialize_with = "marked"`, the derive decodes a missing key to `None`; `marked` rejects an explicit `null`.
fn marked<'de, D, T>(source: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(source).map(Some)
}

/// With `default` and `deserialize_with = "served"`, the derive decodes a missing key to `None`; `served` rejects an explicit `null`.
fn served<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Option<Keyed<Served>>, D::Error> {
    Keyed::deserialize(source).map(Some)
}

/// With `default` and `deserialize_with = "joined"`, the derive decodes a missing key to `None`; `joined` rejects an explicit `null`.
fn joined<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Option<u32>, D::Error> {
    u32::deserialize(source).map(Some)
}

fn present<'de, D, T>(source: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(source).map(Some)
}

fn keyed<'de, D, T>(source: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Keyed::deserialize(source).map(|Keyed(value)| Some(value))
}

/// With `default` and `deserialize_with = "paced"`, the derive decodes a missing key to `None`; `paced` rejects an explicit `null`.
fn paced<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Option<Keyed<Shared>>, D::Error> {
    Keyed::deserialize(source).map(Some)
}

/// With `default` and `deserialize_with = "rates"`, the derive decodes a missing key to `None`; `rates` rejects an explicit `null`.
fn rates<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Option<Keyed<Rated>>, D::Error> {
    Keyed::deserialize(source).map(Some)
}

/// `Keyed<T>` decodes `T` from a JSON object alone. A derived struct decoder also reads an array as the struct's members in declaration order.
struct Keyed<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Keyed<T> {
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        struct Object<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
            type Value = T;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map))
            }
        }
        source.deserialize_map(Object(PhantomData)).map(Keyed)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Count {
    hit: u64,
    other: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Drained {
    load: Keyed<Count>,
    steady: Keyed<Count>,
    saturation: Keyed<Count>,
    #[serde(default)]
    restart: Option<Keyed<Count>>,
    #[serde(default)]
    refill: Option<Keyed<Count>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Carried {
    commands: u64,
    members: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Written {
    load: Keyed<Carried>,
    steady: Keyed<Carried>,
    saturation: Keyed<Carried>,
    #[serde(default)]
    restart: Option<Keyed<Carried>>,
    #[serde(default)]
    refill: Option<Keyed<Carried>>,
}

type Second = (
    Option<u32>,
    Option<u64>,
    Option<u64>,
    u64,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
    Option<u64>,
);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Seconds {
    load: Vec<Second>,
    steady: Vec<Second>,
    saturation: Vec<Second>,
    #[serde(default)]
    restart: Option<Vec<Second>>,
    #[serde(default)]
    refill: Option<Vec<Second>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Shaped {
    read_ops: u32,
    read_commands: u32,
    read_ahead: u8,
    buffer_bytes: u32,
    table_depth: u16,
    metadata_commands: u32,
    #[serde(default, deserialize_with = "joined")]
    write_join: Option<u32>,
    #[serde(default)]
    best_fit: bool,
    #[serde(default)]
    hold_full: bool,
    sha256: String,
}

/// A record's `bodies` member: the word `whole` alone, or the word `fragments` with where a fill's latency begins, how its fragments arrive, their pace, their buffers and the turn's bounds.
#[derive(Deserialize)]
#[serde(untagged)]
enum Bodied {
    Whole(Keyed<Worded>),
    Fragments(Keyed<Readied>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Worded {
    word: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Readied {
    word: String,
    begins: String,
    arrival: String,
    pace_us: u64,
    gap_ns: u64,
    buffer_bytes: u64,
    arena_bytes: u64,
    lies: String,
    fragment_at: u64,
    check: String,
    edged: Vec<bool>,
    #[serde(deserialize_with = "stated")]
    checker_cpu: Option<u64>,
    turn_fragments: u32,
    turn_copy_bytes: u64,
}

/// One phase of a record's `fragments` member.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Checked {
    bodies: u64,
    checked: u64,
    mismatched: u64,
    ahead: u64,
    checks_us: u64,
    checks_us_max: u64,
    lists: u64,
    copied: u64,
    unlisted: u64,
    by_checker: u64,
    by_owner: u64,
    waited: u64,
    first_lent: u64,
    first_copied: u64,
    last_lent: u64,
    last_copied: u64,
    turns: u64,
    checker_turns: u64,
}

pub(crate) const ONE_COUNT: &str = "one count";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bounded {
    gets: u32,
    fills: u32,
}

impl Bounded {
    fn held(&self, class: &str, fills: Option<u32>) -> bool {
        self.gets > 0 && Some(self.fills) == fills.filter(|&fills| fills > 0) && unsealed(class)
    }
}

fn unsealed(class: &str) -> bool {
    class == "characterization"
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Counts {
    One(String),
    Apart(Keyed<Bounded>),
}

impl Counts {
    fn held(&self, class: &str, fills: Option<u32>) -> bool {
        match self {
            Self::One(word) => word == ONE_COUNT,
            Self::Apart(Keyed(bounds)) => bounds.held(class, fills),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Kinds {
    gets: Keyed<Places>,
    fills: Keyed<Places>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Places {
    most: u64,
    waited: u64,
    #[serde(deserialize_with = "stated")]
    wait_p99_us: Option<u64>,
}

impl Bodied {
    fn fragments(&self) -> bool {
        matches!(self, Self::Fragments(_))
    }

    /// Whether the member is one the measure command writes beside `compare`. `fragments` stands beside the edges compare alone, with a buffer that holds a header and a fragment, an arena of a buffer or more and a turn of one fragment or more. With no pace and no gap it begins at the offer and arrives in the turn; with a pace of 1 to 1000000 us and a gap of 1 ns or more within it, it begins at the last landing and is a diagnostic.
    fn held(&self, compare: &str) -> bool {
        use super::arrival::{
            AT, AT_LANDING, AT_OFFER, FRAGMENT, IN_TURN, LIES, PACED, TAGGED, Word,
        };
        let (fragment, at) = (FRAGMENT as u64, AT as u64);
        match self {
            Self::Whole(Keyed(whole)) => whole.word == Word::Whole.word(),
            Self::Fragments(Keyed(readied)) => {
                let said = (readied.begins.as_str(), readied.arrival.as_str());
                let paced = match (readied.pace_us, readied.gap_ns) {
                    (0, 0) => said == (AT_OFFER, IN_TURN),
                    (1..=1_000_000, gap_ns) => {
                        (1..=readied.pace_us * 1000).contains(&gap_ns)
                            && said == (AT_LANDING, PACED)
                    }
                    _ => false,
                };
                readied.word == Word::Fragments.word()
                    && compare == "edges"
                    && paced
                    && readied.buffer_bytes >= fragment + at
                    && readied.arena_bytes >= readied.buffer_bytes
                    && readied.lies == LIES
                    && readied.fragment_at == at
                    && readied.check == TAGGED
                    && readied.edged.len() == 2
                    && readied.checker_cpu.is_none_or(|cpu| cpu < 1 << 16)
                    && readied.turn_fragments > 0
                    && readied.turn_copy_bytes >= fragment
            }
        }
    }
}

fn clocked(clock: &str) -> bool {
    ["scripted", "segment", "segment-untrusted"].contains(&clock)
}

fn compared(word: &str) -> bool {
    ["whole", "edges"].contains(&word)
}

fn caused(untrusted: bool, cause: Option<&str>) -> bool {
    match cause {
        Some(cause) => untrusted && !cause.is_empty(),
        None => !untrusted,
    }
}

fn paired(class: &str, compare: &str) -> bool {
    compare != "edges" || class == "characterization"
}

fn drawn(compare: &str, pool_bytes: Option<u64>) -> bool {
    pool_bytes.is_some_and(|bytes| bytes > 0) == (compare == "edges")
}

fn trusted(class: &str, clock: &str) -> bool {
    clock != "segment-untrusted" || class == "characterization"
}

fn journaled(word: &str) -> bool {
    ["closed", "open"].contains(&word)
}

fn phased(phases: &[String]) -> bool {
    phases.iter().map(String::as_str).eq(PHASES)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Owned {
    owner: u64,
    recovery: u64,
    #[serde(default)]
    node: Option<u64>,
    #[serde(default)]
    arena_node: Option<u64>,
    #[serde(default)]
    storage_node: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Warmed {
    install_run: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generated {
    pattern_bytes: u64,
    pattern_us: u64,
    hit_bytes: u64,
    compared_bytes: u64,
    span_us: u64,
    share_ppm: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shared {
    bytes: u64,
    interval: u64,
    owners: u32,
}

fn shared(share: Option<&Keyed<Shared>>) -> bool {
    let most = crate::storage::recovery::io_share::MAX_OWNERS;
    share.is_none_or(|Keyed(share)| {
        share.bytes > 0 && share.interval > 0 && (1..=most).contains(&share.owners)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pages {
    share: u64,
    arena: u64,
    free: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Reported {
    sent: u64,
    ended: u64,
    given_up: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Answered {
    #[serde(deserialize_with = "stated")]
    p99: Option<u64>,
    #[serde(deserialize_with = "stated")]
    max: Option<u64>,
}

/// The member `serving` of a record whose owner served a Report window on a running clock.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Served {
    clock: String,
    period_us: u64,
    deadline_us: u64,
    reports: Keyed<Reported>,
    answer_us: Keyed<Answered>,
    start_gap_us_max: u64,
}

/// The member `volume_rates` of a record whose run stated the two rates of its volume.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rated {
    operations: u64,
    bytes_per_s: u64,
}

/// A run states both rates above 0, or no member.
fn rated(rates: Option<&Keyed<Rated>>) -> bool {
    rates.is_none_or(|Keyed(rates)| rates.operations > 0 && rates.bytes_per_s > 0)
}

fn hex(text: &str, digits: usize) -> bool {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    text.len() == digits && text.bytes().all(hex)
}

/// `Record` describes the `cell-record` schema. `Record::failed` treats `Some(unsynced)` as a failure mark.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "the members the merge reads no value of are decoded for their JSON type alone"
)]
struct Record {
    form: u64,
    run: String,
    cycle: u64,
    kind: String,
    seed: u64,
    class: String,
    commit: String,
    #[serde(deserialize_with = "stated")]
    executable_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    tools_sha256: Option<String>,
    rustc: String,
    #[serde(deserialize_with = "stated")]
    install_patches: Option<String>,
    commit_patches: String,
    load_source: String,
    #[serde(deserialize_with = "stated")]
    load_start: Option<String>,
    #[serde(deserialize_with = "stated")]
    load_end: Option<String>,
    workload_sha256: String,
    #[serde(deserialize_with = "stated")]
    wc_manifest_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    samples_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    targets_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    io: Option<Map<String, Value>>,
    #[serde(deserialize_with = "stated")]
    shape: Option<Keyed<Shaped>>,
    clock: String,
    #[serde(deserialize_with = "stated")]
    clock_cause: Option<String>,
    #[serde(deserialize_with = "stated")]
    shape_selected: Option<bool>,
    #[serde(default, deserialize_with = "marked")]
    shape_scope: Option<String>,
    #[serde(rename = "shape_run", deserialize_with = "stated")]
    _shape_run: Option<Map<String, Value>>,
    #[serde(rename = "shape_product", deserialize_with = "stated")]
    _shape_product: Option<Map<String, Value>>,
    #[serde(default, deserialize_with = "rates")]
    volume_rates: Option<Keyed<Rated>>,
    compare: String,
    #[serde(deserialize_with = "stated")]
    pool_bytes: Option<u64>,
    #[serde(deserialize_with = "stated")]
    concurrency: Option<u32>,
    #[serde(deserialize_with = "stated")]
    fills_in_flight: Option<u32>,
    #[serde(default, deserialize_with = "paced")]
    recovery_share: Option<Keyed<Shared>>,
    phases: Vec<String>,
    journal: String,
    bodies: Bodied,
    #[serde(default, deserialize_with = "marked")]
    fragments: Option<Keyed<std::collections::BTreeMap<String, Keyed<Checked>>>>,
    #[serde(default, deserialize_with = "marked")]
    bounds: Option<Keyed<Bounded>>,
    #[serde(default, deserialize_with = "marked")]
    in_flight: Option<Keyed<std::collections::BTreeMap<String, Keyed<Kinds>>>>,
    cpus: Keyed<Owned>,
    warm: Keyed<Warmed>,
    #[serde(deserialize_with = "stated")]
    generator: Option<Keyed<Generated>>,
    #[serde(deserialize_with = "stated")]
    hugepages: Option<Keyed<Pages>>,
    opens: Vec<Value>,
    gets_reported_from_draining: Keyed<Drained>,
    payload_writes: Keyed<Written>,
    drive_seconds: Keyed<Seconds>,
    #[serde(deserialize_with = "stated")]
    restart_wait_us: Option<u64>,
    #[serde(deserialize_with = "stated")]
    cut: Option<String>,
    #[serde(deserialize_with = "stated")]
    teardown: Option<String>,
    #[serde(deserialize_with = "stated")]
    unstopped: Option<String>,
    #[serde(deserialize_with = "stated")]
    release: Option<String>,
    #[serde(deserialize_with = "stated")]
    kernel_read: Option<String>,
    #[serde(deserialize_with = "stated")]
    judge: Option<String>,
    measures: u64,
    #[serde(deserialize_with = "stated")]
    verdict: Option<String>,
    #[serde(deserialize_with = "stated")]
    limit: Option<String>,
    authority: String,
    coverage: String,
    exit: u64,
    #[serde(default, deserialize_with = "marked")]
    unsynced: Option<String>,
    #[serde(default, deserialize_with = "served")]
    serving: Option<Keyed<Served>>,
    #[serde(default, deserialize_with = "marked")]
    store: Option<String>,
    #[serde(default, deserialize_with = "present")]
    journal_opening: Option<Option<Keyed<Opening>>>,
    #[serde(default, deserialize_with = "keyed")]
    journal_phases: Option<HashMap<String, Keyed<JournalPhase>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Opening {
    region_blocks: u64,
    share_bytes: u64,
    share_interval_us: u64,
    pass_unit_ns: u64,
    pass_run_units: u32,
}

impl Opening {
    /// `region_blocks` must match a journal size the measure command can lay out; `share_bytes`, `share_interval_us`, `pass_unit_ns`, and `pass_run_units` must be positive.
    fn planned(&self) -> bool {
        let regions = super::binding::Journal::regions();
        let unit = crate::failover::records::MAX_ROOT_UNIT / crate::storage::IO_UNIT as u64;
        regions.contains(&self.region_blocks)
            && (self.region_blocks - regions.start()).is_multiple_of(unit)
            && self.share_bytes > 0
            && self.share_interval_us > 0
            && self.pass_unit_ns > 0
            && self.pass_run_units > 0
    }

    /// A unit's opening must match its `recovery_share` in byte count and interval.
    fn shares(&self, unit: Option<&Keyed<Shared>>) -> bool {
        let opening = (self.share_bytes, self.share_interval_us);
        unit.is_some_and(|Keyed(share)| (share.bytes, share.interval) == opening)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Opens {
    load: String,
    restart: String,
    refill: String,
}

impl Opens {
    fn worded(&self) -> bool {
        let words = [&self.load, &self.restart, &self.refill];
        words
            .into_iter()
            .all(|word| word == "cold" || word == "warm")
    }
}

fn opens_of(record: &Value) -> Option<Value> {
    let opens = record["opens"].as_array()?;
    let [load, restart, refill] = opens.as_slice() else {
        return None;
    };
    let read = json!({"load": load["open"], "restart": restart["open"], "refill": refill["open"]});
    let worded = Opens::deserialize(&read).is_ok_and(|opens| opens.worded());
    worded.then_some(read)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct JournalPhase {
    #[serde(deserialize_with = "stated")]
    blocks: Option<u64>,
    records: u64,
    fill_bytes_staged: u64,
    fill_bytes_acknowledged: u64,
    publications: u64,
    passes: u64,
    quarantined: u64,
    store_steps: u64,
    page_commits: u64,
    pass_ns: u64,
    pass_bytes_written: u64,
    pass_bytes_read: u64,
    #[serde(deserialize_with = "stated")]
    store_step_ns: Option<u64>,
    refusals: Keyed<Refusals>,
    drain: String,
    #[serde(deserialize_with = "stated")]
    drain_us: Option<u64>,
    #[serde(deserialize_with = "stated")]
    drain_blocks: Option<u64>,
    drain_store_steps: u64,
    #[serde(deserialize_with = "stated")]
    drain_store_step_ns: Option<u64>,
    drain_publications: u64,
    drain_passes: u64,
    drain_quarantined: u64,
    drain_pass_ns: u64,
    drain_pass_bytes_written: u64,
    drain_pass_bytes_read: u64,
}

impl JournalPhase {
    fn whole(&self) -> bool {
        self.fill_bytes_staged >= self.fill_bytes_acknowledged
            && self.drain == super::journal::DRAINS[0]
            && self.drain_us.is_some()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Refusals {
    queue: u64,
    certificate: u64,
    capacity: u64,
    full: u64,
    closed: u64,
    unread: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Identity {
    form: u64,
    run: String,
    cycle: u64,
    bytes: u64,
    serial: String,
    namespace: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MergedUnit {
    state: String,
    serial: String,
    namespace: String,
    cpus: Keyed<Owned>,
    samples_sha256: String,
    #[serde(deserialize_with = "stated")]
    shape_sha256: Option<String>,
    generator: Keyed<Generated>,
    #[serde(deserialize_with = "stated")]
    hugepages: Option<Keyed<Pages>>,
    #[serde(deserialize_with = "stated")]
    clock_cause: Option<String>,
    #[serde(rename = "shape_selected", deserialize_with = "stated")]
    _shape_selected: Option<bool>,
    #[serde(rename = "shape_run", deserialize_with = "stated")]
    _shape_run: Option<Map<String, Value>>,
    #[serde(rename = "shape_product", deserialize_with = "stated")]
    _shape_product: Option<Map<String, Value>>,
    opens: Keyed<Opens>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spanned {
    begin_us: u64,
    end_us: u64,
    rows: u64,
    hit_bytes: u64,
    fill_bytes: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MergedPhase {
    phase: String,
    begin_us: u64,
    #[serde(deserialize_with = "stated")]
    command_us: Option<u64>,
    end_us: u64,
    units: Vec<Keyed<Spanned>>,
    rows: u64,
    hit_bytes: u64,
    fill_bytes: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "the members the merge reads no value of are decoded for their JSON type alone"
)]
struct Merged {
    form: u64,
    #[serde(deserialize_with = "stated")]
    run: Option<String>,
    #[serde(deserialize_with = "stated")]
    cycle: Option<u64>,
    #[serde(deserialize_with = "stated")]
    kind: Option<String>,
    #[serde(deserialize_with = "stated")]
    class: Option<String>,
    #[serde(deserialize_with = "stated")]
    seed: Option<u64>,
    #[serde(deserialize_with = "stated")]
    commit: Option<String>,
    #[serde(deserialize_with = "stated")]
    executable_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    tools_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    workload_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    shape: Option<Keyed<Shaped>>,
    #[serde(deserialize_with = "stated")]
    clock: Option<String>,
    #[serde(deserialize_with = "stated")]
    compare: Option<String>,
    #[serde(deserialize_with = "stated")]
    pool_bytes: Option<u64>,
    #[serde(deserialize_with = "stated")]
    concurrency: Option<u32>,
    #[serde(default, deserialize_with = "rates")]
    volume_rates: Option<Keyed<Rated>>,
    #[serde(deserialize_with = "stated")]
    fills_in_flight: Option<u32>,
    #[serde(deserialize_with = "stated")]
    journal: Option<String>,
    #[serde(deserialize_with = "stated")]
    bodies: Option<Bodied>,
    #[serde(deserialize_with = "stated")]
    bounds: Option<Counts>,
    #[serde(deserialize_with = "stated")]
    recovery_share: Option<Keyed<Shared>>,
    units: Vec<Keyed<MergedUnit>>,
    phases: Vec<Keyed<MergedPhase>>,
    bound_ppm: u64,
    #[serde(deserialize_with = "stated")]
    samples_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    refusal: Option<String>,
    exit: u64,
}

impl Merged {
    fn written(&self) -> bool {
        let exit = u64::from(self.refusal.is_some());
        let digest = match &self.samples_sha256 {
            Some(text) => exit == 0 && !self.units.is_empty() && hex(text, 64),
            None => exit == 1,
        };
        let listed = !self.units.is_empty();
        let stated = self
            .refusal
            .as_deref()
            .is_none_or(|refusal| self.caused(refusal));
        let whole = self.compare.as_deref() != Some("edges");
        let untrusted = self.clock.as_deref() == Some("segment-untrusted");
        let agreed = self.refusal.is_none() || !self.phases.is_empty();
        let copied = |(at, Keyed(unit)): (usize, &Keyed<MergedUnit>)| {
            let shared = agreed || at == 0;
            let cause = unit.clock_cause.as_deref();
            unit.copied(self.bound_ppm, shared && whole) && (!shared || caused(untrusted, cause))
        };
        let mut paths = HashSet::new();
        let warm = |Keyed(unit): &Keyed<MergedUnit>| unit.opens.0.restart == "warm";
        let restarted = self.journal.as_deref() != Some("open")
            || self.class.as_deref() == Some("characterization")
            || self.units.iter().all(warm);
        let units = self.units.len() <= UNITS_MAX
            && restarted
            && self.units.iter().enumerate().all(copied)
            && (self.units.iter()).all(|Keyed(unit)| paths.insert(Path::new(&unit.state)));
        let phased = match self.phases.len() {
            0 => exit == 1,
            _ => listed && self.phased() && self.joined(),
        };
        let bounded = (1..=1_000_000).contains(&self.bound_ppm);
        let compared = self.compared();
        self.exit == exit && stated && digest && compared && units && phased && bounded
    }

    fn compared(&self) -> bool {
        let Some(Keyed(first)) = self.units.first() else {
            let unstated = [
                self.run.is_none(),
                self.cycle.is_none(),
                self.kind.is_none(),
                self.class.is_none(),
                self.seed.is_none(),
                self.commit.is_none(),
                self.executable_sha256.is_none(),
                self.tools_sha256.is_none(),
                self.workload_sha256.is_none(),
                self.shape.is_none(),
                self.clock.is_none(),
                self.compare.is_none(),
                self.pool_bytes.is_none(),
                self.concurrency.is_none(),
                self.volume_rates.is_none(),
                self.fills_in_flight.is_none(),
                self.journal.is_none(),
                self.bodies.is_none(),
                self.bounds.is_none(),
                self.recovery_share.is_none(),
            ];
            return unstated.iter().all(|&none| none);
        };
        let classed = (self.class.as_deref()).zip(self.compare.as_deref());
        let sealed = (self.class.as_deref()).zip(self.clock.as_deref());
        let owned = self.clock.as_deref().is_some_and(clocked)
            && self.compare.as_deref().is_some_and(compared)
            && classed.is_some_and(|(class, compare)| paired(class, compare))
            && sealed.is_some_and(|(class, clock)| trusted(class, clock))
            && (self.compare.as_deref()).is_some_and(|compare| drawn(compare, self.pool_bytes))
            && self.concurrency.is_some_and(|slots| slots > 0)
            && rated(self.volume_rates.as_ref())
            && self.fills_in_flight.is_some_and(|fills| fills > 0)
            && self.journal.as_deref().is_some_and(journaled)
            && (self.bodies.as_ref().zip(self.compare.as_deref()))
                .is_some_and(|(bodies, compare)| bodies.held(compare))
            && (self.bounds.as_ref().zip(self.class.as_deref()))
                .is_some_and(|(bounds, class)| bounds.held(class, self.fills_in_flight))
            && shared(self.recovery_share.as_ref());
        if !owned {
            return false;
        }
        let compared = (
            &self.run,
            &self.cycle,
            &self.kind,
            &self.class,
            &self.seed,
            &self.commit,
            &self.executable_sha256,
            &self.tools_sha256,
            &self.workload_sha256,
        );
        let (
            Some(run),
            Some(_),
            Some(kind),
            Some(class),
            Some(seed),
            Some(commit),
            Some(executable),
            Some(tools),
            Some(workload),
        ) = compared
        else {
            return false;
        };
        let header = Header {
            kind: kind.clone(),
            seed: *seed,
            workload_sha256: workload.clone(),
        };
        let shaped = match (&self.shape, &first.shape_sha256) {
            (None, None) => Some(None),
            (Some(Keyed(shape)), Some(digest))
                if shape.sha256 == *digest && shape.stated(Arena::of(kind)) =>
            {
                shape.charged(Arena::of(kind)).ok().map(Some)
            }
            _ => None,
        };
        let Some(arena) = shaped else {
            return false;
        };
        let held = match self.phases.is_empty() {
            true => &self.units[..1],
            false => &self.units[..],
        };
        let arenas = held.iter().all(|Keyed(unit)| {
            (unit.hugepages.as_ref()).is_none_or(|Keyed(pages)| pages.of_arena(arena))
        });
        let digests = hex(executable, 64) && hex(tools, 64);
        admitted_header(run, &header, class, commit) && digests && arenas
    }

    fn volumes(&self) -> bool {
        volume_kind(self.kind.as_deref())
    }

    fn devices(&self) -> Vec<Device<'_>> {
        (self.units.iter())
            .map(|Keyed(unit)| Device {
                serial: &unit.serial,
                namespace: &unit.namespace,
                owner: unit.cpus.0.owner,
            })
            .collect()
    }

    fn joined(&self) -> bool {
        let units = || self.units.iter().map(|Keyed(unit)| unit);
        let shaped = units().all(|unit| unit.shape_sha256.is_some() == self.shape.is_some());
        let pages: Vec<_> = units().map(MergedUnit::pages).collect();
        distinct(&self.devices(), self.volumes()).is_ok() && shaped && paged(&pages).is_ok()
    }

    /// Whether the refusal names an entry of another writer at the samples' name.
    fn leaves_another_s_samples(&self) -> bool {
        let left = Note::Another(SAMPLES).text(&io::ErrorKind::Other);
        let refusal = self.refusal.as_deref().unwrap_or_default();
        refusal.split("; ").any(|note| note == left)
    }

    fn caused(&self, refusal: &str) -> bool {
        if self.units.is_empty() {
            return !refusal.is_empty();
        }
        let mut cause = refusal;
        while let Some((ahead, note)) = cause.rsplit_once("; ")
            && noted(note)
        {
            cause = ahead;
        }
        if !self.phases.is_empty() {
            return noted(cause);
        }
        let reading = |volumes| distinct(&self.devices(), volumes).err();
        let [stated, volumes] = [self.volumes(), true].map(reading);
        let shared = [&stated, &volumes]
            .into_iter()
            .flatten()
            .any(|why| why == cause);
        shared || (stated.is_none() && self.later(cause))
    }

    fn later(&self, cause: &str) -> bool {
        let states: Vec<&Path> = (self.units.iter())
            .map(|Keyed(unit)| Path::new(&unit.state))
            .collect();
        let keyed = COMPARED.iter().copied().chain(["bytes"]);
        let unlikes = (states.iter().enumerate().skip(1))
            .flat_map(|(k, dir)| keyed.clone().map(move |key| named(k, dir)(unlike(key))));
        let loads = (states.iter().enumerate().skip(1))
            .map(|(k, dir)| named(k, dir)(LOAD_DIFFERS.to_owned()));
        let pages: Vec<_> = (self.units.iter())
            .map(|Keyed(unit)| unit.pages())
            .collect();
        let paging = paged(&pages).err().map(|(k, why)| match k {
            Some(k) => named(k, states[k])(why),
            None => why,
        });
        let closed = [passes(FILE_LIMIT), NO_MEMORY.to_owned()].into_iter();
        let summed = PHASES.iter().map(|phase| unsummed(phase));
        let whole = (unlikes.chain(paging).chain(closed).chain(summed)).any(|text| text == cause);
        let opened = loads.chain([NOT_IN_STEP.to_owned()]);
        whole
            || opened
                .into_iter()
                .any(|opening| cause.starts_with(&opening))
    }

    fn phased(&self) -> bool {
        let mut ended = 0;
        let each = |(Keyed(phase), word): (&Keyed<MergedPhase>, &str)| {
            let after = ended <= phase.begin_us;
            ended = phase.end_us;
            after && phase.formed(word, self.units.len())
        };
        let formed = self.phases.len() == PHASES.len() && self.phases.iter().zip(PHASES).all(each);
        let edges = self.compare.as_deref() == Some("edges");
        let generated = |(Keyed(entry), Keyed(unit)): (&Keyed<Spanned>, &Keyed<MergedUnit>)| {
            let Keyed(generator) = &unit.generator;
            let span_us = entry.end_us.checked_sub(entry.begin_us);
            let read = !edges || generator.compared_bytes <= entry.rows.saturating_mul(MAX_RECORD);
            read && (entry.hit_bytes, span_us) == (generator.hit_bytes, Some(generator.span_us))
        };
        let saturated = |Keyed(saturation): &Keyed<MergedPhase>| {
            saturation.units.iter().zip(&self.units).all(generated)
        };
        let rows = (self.phases.iter())
            .map(|Keyed(phase)| phase.rows)
            .try_fold(0, u64::checked_add);
        let lined = rows.and_then(|rows| rows.checked_mul(ROW_LINE_MIN));
        let bounded = lined.is_some_and(|bytes| bytes <= FILE_LIMIT);
        formed && bounded && self.phases.get(SATURATION).is_some_and(saturated)
    }
}

impl MergedUnit {
    fn copied(&self, bound_ppm: u64, whole: bool) -> bool {
        let (Keyed(cpus), Keyed(generator)) = (&self.cpus, &self.generator);
        let shaped = (self.shape_sha256.as_deref()).is_none_or(|digest| hex(digest, 64));
        let pages = (self.hugepages.as_ref()).is_none_or(|Keyed(pages)| pages.admitted());
        let device = device_named(&self.serial, &self.namespace);
        let generated = generator.admitted(bound_ppm, whole).is_ok();
        let Keyed(opens) = &self.opens;
        listable(&self.state)
            && opens.worded()
            && hex(&self.samples_sha256, 64)
            && shaped
            && cpus.admitted()
            && device
            && generated
            && pages
    }

    fn pages(&self) -> Option<(u64, u64)> {
        (self.hugepages.as_ref()).map(|Keyed(pages)| (pages.share, pages.free))
    }
}

fn device_named(serial: &str, namespace: &str) -> bool {
    serial_admitted(serial) && node_name(namespace)
}

impl Generated {
    pub(crate) fn admitted(&self, bound_ppm: u64, whole: bool) -> Result<(), String> {
        let (hit_bytes, compared_bytes) = (self.hit_bytes, self.compared_bytes);
        let paired = match whole {
            true => (hit_bytes == 0) == (compared_bytes == 0),
            false => hit_bytes == 0 || compared_bytes != 0,
        };
        if hit_bytes == u64::MAX || !paired {
            return Err(format!(
                "{RECORD} holds a generator of hit_bytes or compared_bytes the measure command never states"
            ));
        }
        let share = self.share_ppm;
        let stated = self.pattern_bytes == PATTERN_BYTES as u64
            && self.pattern_us > 0
            && (compared_bytes >= hit_bytes || !whole)
            && share_ppm(compared_bytes, self.pattern_us, self.span_us) == Some(share);
        if !stated {
            return Err(format!(
                "{RECORD} holds a generator whose share_ppm its members do not state"
            ));
        }
        if share >= bound_ppm {
            return Err(format!(
                "the generator's share of {share} ppm is at or above the bound of {bound_ppm}"
            ));
        }
        Ok(())
    }
}

impl Pages {
    fn admitted(&self) -> bool {
        1 <= self.arena
            && self.arena <= ARENA_PAGES_MAX
            && self.arena <= self.share
            && self.share <= self.free
    }

    fn of_arena(&self, charged: Option<u64>) -> bool {
        charged.is_none_or(|charged| charged == self.arena)
    }
}

pub(crate) const OFF_NODE: &str = "states an arena_node or a storage_node other than the memory node of its cpus, which reads 0 where they state none";

impl Owned {
    fn counted(&self) -> bool {
        let owner = self.owner < u64::from(spdk_sys::RTE_MAX_LCORE);
        owner && (1..MAX_CPUS as u64).contains(&self.recovery)
    }

    fn placed(&self) -> bool {
        let node = self.node.unwrap_or(0);
        let placed = [self.arena_node, self.storage_node];
        placed.iter().flatten().all(|stated| *stated == node)
    }

    fn admitted(&self) -> bool {
        self.counted() && self.placed()
    }
}

impl MergedPhase {
    fn formed(&self, word: &str, units: usize) -> bool {
        let entries = || self.units.iter().map(|Keyed(entry)| entry);
        let spanned = entries().all(|entry| entry.begin_us <= entry.end_us);
        let begin_us = entries().map(|entry| entry.begin_us).min();
        let end_us = entries().map(|entry| entry.end_us).max();
        let first_end = entries().map(|entry| entry.end_us).min();
        let command = match self.command_us {
            Some(at) => {
                commanded(word) && self.begin_us <= at && first_end.is_some_and(|end| at <= end)
            }
            None => !commanded(word),
        };
        let sum = |figure: fn(&Spanned) -> u64| entries().map(figure).try_fold(0, u64::checked_add);
        let sums = [
            sum(|entry| entry.rows),
            sum(|entry| entry.hit_bytes),
            sum(|entry| entry.fill_bytes),
        ];
        let stated = [self.rows, self.hit_bytes, self.fill_bytes].map(Some);
        let held = |entry: &Spanned| counted(entry.rows, entry.hit_bytes, entry.fill_bytes);
        let hitless = |entry: &Spanned| entry.hit_bytes == 0;
        let first = entries().next().map(|entry| (entry.rows, entry.fill_bytes));
        let loaded = match word {
            "load" => {
                let alike = entries().all(|entry| Some((entry.rows, entry.fill_bytes)) == first);
                let filled = first.is_some_and(|(rows, fill_bytes)| rows > 0 && fill_bytes >= rows);
                alike && filled && entries().all(hitless)
            }
            "refill" => entries().all(hitless),
            _ => true,
        };
        self.phase == word
            && self.units.len() == units
            && spanned
            && (begin_us, end_us) == (Some(self.begin_us), Some(self.end_us))
            && command
            && sums == stated
            && entries().all(held)
            && loaded
    }
}

impl Shaped {
    fn values(&self) -> Values {
        Values {
            read_ops: self.read_ops,
            read_commands: self.read_commands,
            read_ahead: self.read_ahead,
            buffer_bytes: self.buffer_bytes,
            table_depth: self.table_depth,
            metadata_commands: self.metadata_commands,
            write_join: self.write_join.unwrap_or(0),
            best_fit: self.best_fit,
            hold_full: self.hold_full,
            read_buffers: None,
            write_buffers: None,
            read_buffer_bytes: None,
            fills: None,
            gets: None,
            packets: None,
            kept_tails: false,
            shared_tails: false,
            short_removals: false,
            kept_bytes: crate::storage::KeptBytes::NONE,
        }
    }

    fn stated(&self, arena: Arena) -> bool {
        hex(&self.sha256, 64) && self.formed(arena)
    }

    fn formed(&self, arena: Arena) -> bool {
        let values = self.values();
        let depth = u32::from(self.table_depth);
        let pooled = arena.pooled(&values).is_some_and(|pools| pools.is_ok());
        let granted = granted(IO_UNIT as u64, &values);
        let table = granted.as_ref().is_ok_and(|granted| depth <= granted.depth);
        let join = values.write_join;
        let joined =
            granted.is_ok_and(|granted| join <= granted.transfer) && super::binding::joins(join);
        let shares = limits().is_ok_and(|limits| {
            let taken = [
                self.read_commands,
                self.metadata_commands,
                limits.commands(),
            ];
            taken.into_iter().map(u64::from).sum::<u64>() < u64::from(depth)
        });
        self.read_ops > 0
            && self.read_commands > 0
            && self.metadata_commands > 0
            && pooled
            && self.buffer_bytes.is_multiple_of(CHUNK_LEN)
            && depth >= TICK.submit_burst.max(TICK.terminal_burst)
            && table
            && shares
            && self.read_ahead <= MAX_READ_AHEAD
            && self.write_join != Some(0)
            && join.is_multiple_of(IO_UNIT as u32)
            && joined
    }

    pub(crate) fn charged(&self, arena: Arena) -> Result<u64, String> {
        let pools = match arena.pooled(&self.values()) {
            Some(Ok(pools)) => pools,
            Some(Err(why)) => return Err(format!("the buffer pools: {why}")),
            None => return Err("the buffer pools: counts above 32 bits".to_owned()),
        };
        budgeted(&pools)?;
        let arrays = read_arrays(self.read_ops);
        let held = EngineBudget::new(ENGINE_BUDGET).charge(arrays);
        held.map_err(|_| {
            format!(
                "the read records, the ready set and the waiting set take {arrays} bytes, above {ENGINE_BUDGET}"
            )
        })?;
        Ok(arena_pages(&pools))
    }
}

impl Record {
    fn failed(&self) -> bool {
        let marks = [
            &self.cut,
            &self.teardown,
            &self.unstopped,
            &self.release,
            &self.judge,
            &self.limit,
            &self.unsynced,
        ];
        let Keyed(drained) = &self.gets_reported_from_draining;
        let phases = [
            Some(&drained.load),
            Some(&drained.steady),
            Some(&drained.saturation),
            drained.restart.as_ref(),
            drained.refill.as_ref(),
        ];
        let counted = phases.iter().flatten();
        marks.iter().any(|mark| mark.is_some())
            || self.kernel_read.is_none()
            || counted.into_iter().any(|Keyed(count)| count.hit > 0)
    }

    fn five(&self) -> bool {
        let (Keyed(drained), Keyed(written)) =
            (&self.gets_reported_from_draining, &self.payload_writes);
        drained.restart.is_some()
            && drained.refill.is_some()
            && written.restart.is_some()
            && written.refill.is_some()
    }

    fn header(&self) -> Option<String> {
        let digest = |stated: &Option<String>| stated.as_deref().is_some_and(|text| hex(text, 64));
        let header = Header {
            kind: self.kind.clone(),
            seed: self.seed,
            workload_sha256: self.workload_sha256.clone(),
        };
        let held = admitted_header(&self.run, &header, &self.class, &self.commit)
            && [
                &self.samples_sha256,
                &self.executable_sha256,
                &self.tools_sha256,
                &self.wc_manifest_sha256,
            ]
            .into_iter()
            .all(digest)
            && (self.targets_sha256.as_deref()).is_none_or(|text| hex(text, 64))
            && (self.shape.as_ref()).is_none_or(|Keyed(shape)| shape.stated(Arena::of(&self.kind)))
            && clocked(&self.clock)
            && compared(&self.compare)
            && paired(&self.class, &self.compare)
            && trusted(&self.class, &self.clock)
            && drawn(&self.compare, self.pool_bytes)
            && self.concurrency.is_some_and(|slots| slots > 0)
            && rated(self.volume_rates.as_ref())
            && self.shape_scope.is_some() == self.volume_rates.is_some()
            && self.fills_in_flight.is_some_and(|fills| fills > 0)
            && shared(self.recovery_share.as_ref())
            && caused(
                self.clock == "segment-untrusted",
                self.clock_cause.as_deref(),
            )
            && journaled(&self.journal)
            && self.stored()
            && self.bodies.held(&self.compare)
            && self.bodies.fragments() == self.fragments.is_some()
            && (self.bounds.as_ref())
                .is_none_or(|Keyed(bounds)| bounds.held(&self.class, self.fills_in_flight))
            && self.bounds.is_some() == self.in_flight.is_some();
        held.then(|| header_line(&header, &self.run))
    }

    fn stored(&self) -> bool {
        let open = (&self.store, &self.journal_opening, &self.journal_phases);
        match (self.journal.as_str(), open) {
            ("open", (Some(store), Some(opening), Some(phases))) => {
                let ran = phases.len();
                let planned = |Keyed(opening): &Keyed<Opening>| opening.planned();
                let shares =
                    |Keyed(opening): &Keyed<Opening>| opening.shares(self.recovery_share.as_ref());
                store == "memory"
                    && self.clock != "scripted"
                    && (opening.is_some() || ran == 0)
                    && opening.as_ref().is_none_or(planned)
                    && opening.as_ref().is_none_or(shares)
                    && phases.values().all(|Keyed(phase)| phase.whole())
                    && (self.phases.len()..=PHASES.len()).contains(&ran)
                    && (PHASES.iter().take(ran)).all(|phase| phases.contains_key(*phase))
            }
            ("open", _) => false,
            (_, (store, opening, phases)) => {
                store.is_none() && opening.is_none() && phases.is_none()
            }
        }
    }
}

fn admitted_header(run: &str, header: &Header, class: &str, commit: &str) -> bool {
    let ruled = Reader(&|_| Some(OsString::from(run))).run().is_ok();
    ruled
        && header.formed()
        && header.seed < SEED_LIMIT
        && CLASSES.contains(&class)
        && hex(commit, 40)
}

fn head(dir: &Path, given: &Path, bound_ppm: u64, built: &str) -> Result<Head, String> {
    let other = |name: &str| format!("{name} is not of the form the measure command writes");
    let record = written(read_text(dir, RECORD)?, RECORD)?;
    // `head` requires a matching `executable_sha256` before interpreting the record under the merging build's rules.
    let stated = record["executable_sha256"].as_str();
    let Some(stated) = stated.filter(|text| hex(text, 64)) else {
        return Err(other(RECORD));
    };
    if stated != built {
        return Err(format!(
            "{RECORD} is of another executable ({stated}) than the one that runs the merge ({built})"
        ));
    }
    let record = of_form(record, RECORD)?;
    let read = Record::deserialize(&record).map_err(|_| other(RECORD))?;
    if read.exit != 0 {
        return Err(format!("{RECORD} reads exit {}", read.exit));
    }
    if read.failed() {
        return Err(format!("{RECORD} reads exit 0 beside a failure"));
    }
    if !phased(&read.phases) {
        return Err(format!(
            "{RECORD} names other phases than the five, and the merge takes units of five phases"
        ));
    }
    if !read.five() {
        return Err(other(RECORD));
    }
    let header = read.header().ok_or_else(|| other(RECORD))?;
    let opens = opens_of(&record).ok_or_else(|| other(RECORD))?;
    if read.journal == "open" && opens["restart"] != "warm" && read.class != "characterization" {
        return Err(format!(
            "{RECORD} reads a restart that opened {} under an open journal, which the class characterization alone takes",
            opens["restart"].as_str().unwrap_or_default()
        ));
    }
    let tallied =
        |Keyed(phase): &Keyed<JournalPhase>| (phase.records, phase.fill_bytes_acknowledged);
    let journal: Vec<(u64, u64)> = (read.journal_phases.as_ref())
        .map(|phases| {
            PHASES
                .iter()
                .filter_map(|name| phases.get(*name))
                .map(tallied)
                .collect()
        })
        .unwrap_or_default();
    let past =
        |why| format!("{RECORD} holds a shape above a byte bound of the merging build: {why}");
    let arena = match &read.shape {
        Some(Keyed(shape)) => Some(shape.charged(Arena::of(&read.kind)).map_err(past)?),
        None => None,
    };
    let Some(Keyed(generator)) = &read.generator else {
        return Err(format!("{RECORD} reads a generator of null"));
    };
    generator.admitted(bound_ppm, read.compare != "edges")?;
    let hugepages = match &read.hugepages {
        None => None,
        Some(Keyed(pages)) if pages.admitted() => {
            if let (false, Some(arena)) = (pages.of_arena(arena), arena) {
                return Err(format!(
                    "{RECORD} holds hugepages of an arena of {} pages, and its shape's pools take {arena}",
                    pages.arena
                ));
            }
            Some((pages.share, pages.free))
        }
        Some(_) => return Err(format!("{RECORD} holds hugepages of another form")),
    };
    let identity = read_json(dir, IDENTITY)?;
    let identity = Identity::deserialize(&identity).map_err(|_| other(IDENTITY))?;
    if !(identity.bytes > 0 && identity.bytes.is_multiple_of(4096)) {
        return Err(other(IDENTITY));
    }
    if (&identity.run, identity.cycle) != (&read.run, read.cycle) {
        return Err(format!(
            "{IDENTITY} is of another run or cycle than {RECORD}"
        ));
    }
    let Keyed(cpus) = read.cpus;
    let device = device_named(&identity.serial, &identity.namespace);
    if !(device && cpus.counted()) {
        return Err(format!(
            "{IDENTITY} or {RECORD} names no device or owner CPU"
        ));
    }
    if !cpus.placed() {
        return Err(format!("{RECORD} {OFF_NODE}"));
    }
    let listed = Listed {
        dir: given.to_owned(),
        record,
        serial: identity.serial,
        namespace: identity.namespace,
    };
    let figures = Figures {
        header,
        owner: cpus.owner,
        bytes: identity.bytes,
        hugepages,
        span_us: generator.span_us,
        hit_bytes: generator.hit_bytes,
        edges_read: (read.compare == "edges").then_some(generator.compared_bytes),
        journal,
    };
    let (file, len) = opened(dir)?;
    Ok(Head {
        listed,
        figures,
        file,
        len,
    })
}

fn unit(head: Head) -> Result<Unit, String> {
    let Head {
        listed,
        figures,
        file,
        len,
    } = head;
    let mut bytes = Vec::new();
    let room = usize::try_from(len.saturating_add(1)).ok();
    if room.is_none_or(|room| bytes.try_reserve_exact(room).is_err()) {
        return Err(format!("{SAMPLES}: no memory for its {len} bytes"));
    }
    let read = file.take(len.saturating_add(1)).read_to_end(&mut bytes);
    read.map_err(|error| format!("{SAMPLES}: {:?}", error.kind()))?;
    if bytes.len() as u64 != len
        || Some(sha256_of(&bytes).as_str()) != listed.record["samples_sha256"].as_str()
    {
        return Err(format!(
            "{SAMPLES} is not the file its record's samples_sha256 names"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{SAMPLES} is no UTF-8"))?;
    let parts = parts(&text, &figures.header)?;
    if parts[LOAD].rows == 0 {
        return Err("the samples file's load holds no fill".to_owned());
    }
    let saturation = &parts[SATURATION];
    let read = (
        saturation.end_us - saturation.begin_us,
        saturation.hit_bytes,
    );
    if (figures.span_us, figures.hit_bytes) != read {
        return Err(format!(
            "{RECORD} holds a generator of another span_us or hit_bytes than its samples' saturation"
        ));
    }
    let unread = |read: u64| !edges_read(read, saturation.hits, saturation.read_gets);
    if figures.edges_read.is_some_and(unread) {
        return Err(format!(
            "{RECORD} holds a generator of compared_bytes that the gets of its samples' saturation cannot have read"
        ));
    }
    for ((phase, part), &(records, bytes)) in PHASES.iter().zip(&parts).zip(&figures.journal) {
        if records != part.fills || bytes < part.fill_bytes {
            return Err(format!(
                "{RECORD} holds a journal of {records} records and {bytes} acknowledged bytes under {phase}, and its samples' {phase} holds {} acknowledged fills of {} body bytes",
                part.fills, part.fill_bytes
            ));
        }
    }
    Ok(Unit {
        listed,
        bytes: figures.bytes,
        hugepages: figures.hugepages,
        parts,
        text,
    })
}

pub(crate) const EDGES_BYTES: u64 = 2 * super::ops::BLOCK as u64;

pub(crate) fn edges_read(compared_bytes: u64, hits: u64, read_gets: u64) -> bool {
    let least = hits.checked_mul(EDGES_BYTES);
    let most = read_gets.saturating_mul(MAX_RECORD);
    least.is_some_and(|least| least <= compared_bytes) && compared_bytes <= most
}

fn named(k: usize, dir: &Path) -> impl Fn(String) -> String + '_ {
    move |why| format!("unit {} {}: {why}", k + 1, dir.display())
}

fn passes(limit: u64) -> String {
    format!("the merged file would pass {limit} bytes")
}

#[cfg(test)]
thread_local! {
    pub(crate) static UNIT_LOCKED: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) type Refusal = (String, Vec<Listed>);

fn unlisted(why: String) -> Refusal {
    (why, Vec::new())
}

type Heads = (Vec<OwnerLock>, Vec<Head>);

/// `built` is the merge executable's SHA-256, which `read_units` compares with each unit's `executable_sha256`.
/// After reading all unit records and identities, `read_units` checks for a shared device or owner CPU before
/// reading any samples. A shared-device or shared-owner-CPU error includes a `Listed` entry for each unit; all other
/// errors carry an empty list.
pub(crate) fn read_units(
    given: &Given,
    limit: u64,
    built: &str,
) -> Result<(Vec<OwnerLock>, Vec<Unit>), Refusal> {
    let (locks, heads) = headed(given, limit, built).map_err(unlisted)?;
    let volume = |head: &Head| volume_kind(head.listed.record["kind"].as_str());
    if let Err(why) = distinct(&devices(&heads), heads.iter().any(volume)) {
        let listed = heads.into_iter().map(|head| head.listed);
        return Err((why, listed.collect()));
    }
    let lines = PHASES.len() as u64 * PHASE_LINES_MAX;
    let rows = |head: &Head| {
        head.len
            .saturating_sub(head.figures.header.len() as u64 + 1 + lines)
    };
    if heads.iter().map(rows).fold(0, u64::saturating_add) > limit {
        return Err(unlisted(passes(limit)));
    }
    let units = (given.units.iter().zip(heads).enumerate())
        .map(|(k, (dir, head))| unit(head).map_err(named(k, dir)))
        .collect::<Result<Vec<_>, _>>();
    Ok((locks, units.map_err(unlisted)?))
}

/// `headed` reads each unit's record and identity under its owner lock and returns the locks and heads in
/// `given.units` order.
fn headed(given: &Given, limit: u64, built: &str) -> Result<Heads, String> {
    if given.units.is_empty() {
        return Err(NO_UNIT.to_owned());
    }
    let (mut locks, mut heads) = (Vec::new(), Vec::new());
    for (k, dir) in given.units.iter().enumerate() {
        let sealed = std::fs::symlink_metadata(dir.join(RECORD));
        let unsealed = match sealed {
            Ok(meta) if meta.is_file() => None,
            Ok(_) => Some(format!("{RECORD} is no regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(format!("no {RECORD}")),
            Err(error) => Some(format!("{RECORD}: {:?}", error.kind())),
        };
        if let Some(why) = unsealed {
            return Err(named(k, dir)(why));
        }
        let lock = OwnerLock::acquire(dir);
        let lock =
            lock.map_err(|error| named(k, dir)(format!("the owner lock: {:?}", error.kind())))?;
        let held = super::binding::held_state(&lock);
        locks.push(lock);
        #[cfg(test)]
        if let Some(behind) = UNIT_LOCKED.take() {
            behind();
        }
        let head = head(&held, dir, given.bound_ppm, built).map_err(named(k, dir))?;
        if head.len > limit {
            let over = format!(
                "{SAMPLES} holds {} bytes, above a samples file's limit of {limit}",
                head.len
            );
            return Err(named(k, dir)(over));
        }
        heads.push(head);
    }
    Ok((locks, heads))
}

fn distinct(units: &[Device<'_>], volumes: bool) -> Result<(), String> {
    let normal: Vec<String> = units
        .iter()
        .map(|unit| serial_normal(unit.serial))
        .collect();
    for (k, unit) in units.iter().enumerate() {
        for (j, other) in units.iter().enumerate().take(k) {
            let serial = unit.serial == other.serial || (volumes && normal[j] == normal[k]);
            let (j, k) = (j + 1, k + 1);
            if serial || unit.namespace == other.namespace {
                return Err(format!("units {j} and {k} hold one device"));
            }
            if unit.owner == other.owner {
                return Err(format!(
                    "units {j} and {k} hold one owner CPU, {}",
                    unit.owner
                ));
            }
        }
    }
    Ok(())
}

struct Device<'d> {
    serial: &'d str,
    namespace: &'d str,
    owner: u64,
}

fn volume_kind(kind: Option<&str>) -> bool {
    kind.is_some_and(|kind| VOLUME_KINDS.contains(&kind))
}

fn devices(heads: &[Head]) -> Vec<Device<'_>> {
    (heads.iter())
        .map(|head| Device {
            serial: &head.listed.serial,
            namespace: &head.listed.namespace,
            owner: head.figures.owner,
        })
        .collect()
}

const PAGES_DIFFER: &str = "hugepages set in one unit and not another, or shares that differ";

/// `paged` admits the units' hugepages, each as `(share, free)`, where every unit or none sets them, all
/// share one count, and the shares sum to at most the most free pages a unit read. Its error carries the index
/// of the first unit whose setting differs from unit 1's, or `None` for the sum.
fn paged(pages: &[Option<(u64, u64)>]) -> Result<(), (Option<usize>, String)> {
    let share = |pages: &Option<(u64, u64)>| pages.map(|(share, _)| share);
    let set = pages.first().and_then(share);
    if let Some(k) = pages.iter().position(|pages| share(pages) != set) {
        return Err((Some(k), PAGES_DIFFER.to_owned()));
    }
    let most = pages
        .iter()
        .filter_map(|pages| pages.map(|(_, free)| free))
        .max();
    if let (Some(share), Some(most)) = (set, most) {
        let summed = share.checked_mul(pages.len() as u64);
        if summed.is_none_or(|summed| summed > most) {
            let count = pages.len();
            return Err((
                None,
                format!(
                    "the {count} shares of {share} pages pass the most free pages a unit read, {most}"
                ),
            ));
        }
    }
    Ok(())
}

fn membered(shape: &Value) -> Value {
    let mut members = shape.clone();
    if let Some(members) = members.as_object_mut() {
        members.remove("sha256");
    }
    members
}

const NO_UNIT: &str = "KESTRIKE_CELL_UNITS names no unit";

pub(crate) fn apart(units: &[Unit]) -> Result<(), String> {
    let first = units.first().ok_or(NO_UNIT)?;
    let differs = |unit: &Unit, key: &str| match key {
        "shape" => membered(&unit.listed.record[key]) != membered(&first.listed.record[key]),
        _ => unit.listed.record[key] != first.listed.record[key],
    };
    for (k, unit) in units.iter().enumerate().skip(1) {
        if let Some(key) = COMPARED.iter().find(|&&key| differs(unit, key)) {
            return Err(named(k, &unit.listed.dir)(unlike(key)));
        }
        if unit.bytes != first.bytes {
            return Err(named(k, &unit.listed.dir)(unlike("bytes")));
        }
        let opening = "journal_opening";
        if unit.listed.record[opening] != first.listed.record[opening] {
            return Err(named(k, &unit.listed.dir)(unlike("journal_opening")));
        }
        let load = |unit: &Unit| (unit.parts[LOAD].rows, unit.parts[LOAD].fill_bytes);
        let ((rows, bytes), (first_rows, first_bytes)) = (load(unit), load(first));
        if (rows, bytes) != (first_rows, first_bytes) {
            return Err(named(k, &unit.listed.dir)(format!(
                "{LOAD_DIFFERS}{rows} fills of {bytes} bytes, and unit 1's {first_rows} fills of {first_bytes} bytes"
            )));
        }
    }
    let pages: Vec<_> = units.iter().map(|unit| unit.hugepages).collect();
    paged(&pages).map_err(|(k, why)| match k {
        Some(k) => named(k, &units[k].listed.dir)(why),
        None => why,
    })
}

fn unlike(key: &str) -> String {
    format!("differs from unit 1 in {key}")
}

const LOAD_DIFFERS: &str = "its load holds ";
const NOT_IN_STEP: &str = "the units were not in step: ";
const NO_MEMORY: &str = "no memory for the merged file";

fn unsummed(phase: &str) -> String {
    format!("the sums of {phase} pass u64")
}

pub(crate) fn in_step(units: &[Unit]) -> Result<(), String> {
    let first = units.first().ok_or(NO_UNIT)?;
    for (k, pair) in PHASES.windows(2).enumerate() {
        let ended = |unit: &&Unit| unit.parts[k].end_us;
        let begun = |unit: &&Unit| unit.parts[k + 1].begin_us;
        let late = units.iter().max_by_key(ended).unwrap_or(first);
        let early = units.iter().min_by_key(begun).unwrap_or(first);
        let (end_us, begin_us) = (ended(&late), begun(&early));
        if begin_us < end_us {
            return Err(format!(
                "{NOT_IN_STEP}{} begins {} at {begin_us}, before {} ended {} at {end_us}",
                early.listed.dir.display(),
                pair[1],
                late.listed.dir.display(),
                pair[0]
            ));
        }
    }
    Ok(())
}

fn span(first: &Unit, units: &[Unit], k: usize) -> (u64, Option<u64>, u64) {
    let parts = || units.iter().map(|unit| &unit.parts[k]);
    let first = &first.parts[k];
    let begin_us = parts()
        .map(|part| part.begin_us)
        .fold(first.begin_us, u64::min);
    let command_us = parts().filter_map(|part| part.command_us).min();
    let end_us = parts().map(|part| part.end_us).fold(first.end_us, u64::max);
    (begin_us, command_us, end_us)
}

pub(crate) fn merged(units: &[Unit], limit: u64) -> Result<String, String> {
    let first = units.first().ok_or(NO_UNIT)?;
    let text = &first.text;
    let header = &text[..text.find('\n').map_or(0, |end| end + 1)];
    let mut lines = Vec::with_capacity(2 * PHASES.len());
    for (k, phase) in PHASES.iter().enumerate() {
        let (begin_us, command_us, end_us) = span(first, units, k);
        let command = command_us.map_or(String::new(), |at| format!(",\"command_us\":{at}"));
        lines.push(format!(
            "{{\"phase\":\"{phase}\",\"begin_us\":{begin_us}{command}}}\n"
        ));
        lines.push(format!("{{\"phase\":\"{phase}\",\"end_us\":{end_us}}}\n"));
    }
    let rows = units
        .iter()
        .flat_map(|unit| unit.parts.iter().map(|part| part.lines.len()));
    let size = (lines.iter().map(String::len).chain(rows))
        .try_fold(header.len(), usize::checked_add)
        .filter(|&size| size as u64 <= limit)
        .ok_or_else(|| passes(limit))?;
    let mut merged = String::new();
    merged
        .try_reserve_exact(size)
        .map_err(|_| NO_MEMORY.to_owned())?;
    merged.push_str(header);
    for (k, phase) in lines.chunks(2).enumerate() {
        merged.push_str(&phase[0]);
        for unit in units {
            merged.push_str(&unit.text[unit.parts[k].lines.clone()]);
        }
        merged.push_str(&phase[1]);
    }
    Ok(merged)
}

pub(crate) fn summed(units: &[Unit]) -> Result<Value, String> {
    let first = units.first().ok_or(NO_UNIT)?;
    let mut phases = Vec::with_capacity(PHASES.len());
    for (k, phase) in PHASES.iter().enumerate() {
        let (mut rows, mut hit_bytes, mut fill_bytes) = (0u64, 0u64, 0u64);
        let mut each = Vec::with_capacity(units.len());
        for unit in units {
            let part = &unit.parts[k];
            let past = || unsummed(phase);
            rows = rows.checked_add(part.rows).ok_or_else(past)?;
            hit_bytes = hit_bytes.checked_add(part.hit_bytes).ok_or_else(past)?;
            fill_bytes = fill_bytes.checked_add(part.fill_bytes).ok_or_else(past)?;
            each.push(json!({
                "begin_us": part.begin_us,
                "end_us": part.end_us,
                "rows": part.rows,
                "hit_bytes": part.hit_bytes,
                "fill_bytes": part.fill_bytes,
            }));
        }
        let (begin_us, command_us, end_us) = span(first, units, k);
        phases.push(json!({
            "phase": phase,
            "begin_us": begin_us,
            "command_us": command_us,
            "end_us": end_us,
            "units": each,
            "rows": rows,
            "hit_bytes": hit_bytes,
            "fill_bytes": fill_bytes,
        }));
    }
    Ok(Value::Array(phases))
}

pub(crate) fn record(
    given: &Given,
    units: &[&Listed],
    phases: Value,
    (samples_sha256, refusal): (Option<String>, Option<String>),
) -> Value {
    let mut record = serde_json::Map::new();
    for key in COMPARED {
        let value = units
            .first()
            .map_or(Value::Null, |unit| match (key, &unit.record[key]) {
                ("bounds", Value::Null) => ONE_COUNT.into(),
                (_, value) => value.clone(),
            });
        // Units that state no rate of their volumes leave the member out, and so does their merge.
        if key != "volume_rates" || !value.is_null() {
            record.insert(key.to_owned(), value);
        }
    }
    record.insert("form".to_owned(), FORM.into());
    let each = units.iter().map(|unit| {
        json!({
            "state": unit.dir.to_string_lossy(),
            "serial": unit.serial,
            "namespace": unit.namespace,
            "cpus": unit.record["cpus"],
            "samples_sha256": unit.record["samples_sha256"],
            "shape_sha256": unit.record["shape"]["sha256"],
            "generator": unit.record["generator"],
            "hugepages": unit.record["hugepages"],
            "clock_cause": unit.record["clock_cause"],
            "shape_selected": unit.record["shape_selected"],
            "shape_run": unit.record["shape_run"],
            "shape_product": unit.record["shape_product"],
            "opens": opens_of(&unit.record),
        })
    });
    record.insert("units".to_owned(), Value::Array(each.collect()));
    record.insert("phases".to_owned(), phases);
    record.insert("bound_ppm".to_owned(), given.bound_ppm.into());
    let exit = u64::from(refusal.is_some());
    record.insert("samples_sha256".to_owned(), samples_sha256.into());
    record.insert("refusal".to_owned(), refusal.into());
    record.insert("exit".to_owned(), exit.into());
    Value::Object(record)
}

fn usage(why: &str) -> i32 {
    super::said::said(format_args!("merge: {why}\n{USAGE}"));
    2
}

pub(crate) fn told(note: &str) {
    super::said::said(format_args!("merge: {note}"));
}

pub(crate) fn identity(dir: &Path) -> io::Result<(u64, u64)> {
    std::fs::metadata(dir).map(|meta| (meta.dev(), meta.ino()))
}

/// `unmarked` admits a run's directory whose earlier files the merge may remove; `placed` reads a directory's
/// device and inode, and `built` returns the digest of the executable that runs the merge.
pub(crate) fn unmarked(
    state: &Path,
    placed: &dyn Fn(&Path) -> io::Result<(u64, u64)>,
    built: &dyn Fn() -> Result<String, String>,
) -> Result<(), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    match std::fs::symlink_metadata(state.join(IDENTITY)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(stated(format!("{IDENTITY}: {:?}", error.kind()))),
        Ok(_) => {
            return Err(stated(format!(
                "the directory of a measure unit, which holds {IDENTITY}"
            )));
        }
    }
    let Some(earlier) = read_text(state, RECORD).map_err(stated)? else {
        return Ok(());
    };
    let foreign = || {
        stated(format!(
            "its {RECORD} is no record of a merge, and the merge removes an earlier merge's files alone"
        ))
    };
    let record = written(Some(earlier), RECORD).map_err(|_| foreign())?;
    // When `executable_sha256` is a 64-digit hex string, `unmarked` requires a matching executable digest before
    // interpreting the record as `Merged`.
    if let Some(stated_by) = record["executable_sha256"]
        .as_str()
        .filter(|text| hex(text, 64))
    {
        match built() {
            Ok(built) if built == stated_by => {}
            Ok(built) => {
                return Err(stated(format!(
                    "its {RECORD} is of another executable ({stated_by}) than the one that runs the merge ({built}), and the merge removes the files of its own build alone"
                )));
            }
            Err(why) => {
                return Err(stated(format!(
                    "its {RECORD} is of the executable {stated_by}, and {why}"
                )));
            }
        }
    }
    let merged = of_form(record, RECORD).ok().map(unitless);
    let merged = merged.and_then(|record| Merged::deserialize(&record).ok());
    let Some(merged) = merged.filter(Merged::written) else {
        return Err(foreign());
    };
    // Limit: a warning that never reached the record, and a file that arrives behind this look, are not seen here.
    if merged.leaves_another_s_samples() {
        match std::fs::symlink_metadata(state.join(SAMPLES)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(stated(format!("{SAMPLES}: {:?}", error.kind()))),
            Ok(_) => {
                return Err(stated(format!(
                    "its {RECORD} says that the {SAMPLES} beside it is another writer's, and the merge removes an earlier merge's files alone"
                )));
            }
        }
    }
    let run = placed(state).map_err(|error| stated(format!("{:?}", error.kind())))?;
    for (k, Keyed(unit)) in merged.units.iter().enumerate() {
        let dir = Path::new(&unit.state);
        match placed(dir) {
            Ok(unit) if unit == run => {
                return Err(stated(format!(
                    "its {RECORD} lists the run's directory as unit {}, and a merge takes no unit of its run's directory",
                    k + 1
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let unread = format!("its device and inode: {:?}", error.kind());
                return Err(stated(format!(
                    "its {RECORD} lists {}",
                    named(k, dir)(unread)
                )));
            }
        }
    }
    Ok(())
}

/// For a path ending in `name/` or `name/.`, `components` makes `name` the final component that `state_rule` checks.
fn entry_rule(dir: &Path, user: u32) -> Result<(), String> {
    let entry: PathBuf = dir.components().collect();
    state_rule(&entry, user)
}

/// `prepared` rejects a unit whose device/inode pair from `placed` matches the run directory's or an earlier unit's. If `placed` returns `NotFound` for a unit, `prepared` continues to the next unit.
pub(crate) fn prepared(
    given: &Given,
    user: u32,
    placed: &dyn Fn(&Path) -> io::Result<(u64, u64)>,
    built: &dyn Fn() -> Result<String, String>,
) -> Result<(), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    settled(&given.state, user)?;
    entry_rule(&given.state, user).map_err(stated)?;
    let run = placed(&given.state).map_err(|error| stated(format!("{:?}", error.kind())))?;
    let mut seen = HashMap::new();
    for (k, dir) in given.units.iter().enumerate() {
        match placed(dir) {
            Ok(unit) if unit == run => return Err(stated("the directory of a unit".to_owned())),
            Ok(unit) => {
                if let Some(j) = seen.insert(unit, k) {
                    let first = named(j, &given.units[j])("and".to_owned());
                    let both = named(k, dir)("one directory by device and inode".to_owned());
                    return Err(format!("KESTRIKE_CELL_UNITS: {first} {both}"));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let unread = format!("its device and inode: {:?}", error.kind());
                return Err(named(k, dir)(unread));
            }
        }
    }
    unmarked(&given.state, placed, built)
}

type Remove<'r> = dyn FnMut(&Path, &str) -> io::Result<()> + 'r;
type Publish<'p> = dyn FnMut(&Path, &str, &[u8]) -> (Option<File>, io::Result<()>) + 'p;
type Retire<'r> = dyn FnMut(&Path, &str, &[File]) -> Vec<io::Error> + 'r;

#[derive(Clone, Copy)]
enum Note<'n> {
    Put(&'n str),
    Print,
    Removal(&'n str),
    Another(&'n str),
    Rewrite,
}

const NOTES: [Note<'static>; 8] = [
    Note::Put(SAMPLES),
    Note::Put(RECORD),
    Note::Print,
    Note::Removal(SAMPLES),
    Note::Removal(RECORD),
    Note::Another(SAMPLES),
    Note::Another(RECORD),
    Note::Rewrite,
];

struct Unnamed;

impl fmt::Debug for Unnamed {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

impl Note<'_> {
    fn text(self, kind: &dyn fmt::Debug) -> String {
        match self {
            Note::Put(name) => format!("{name}: {kind:?}"),
            Note::Print => format!("standard output: {kind:?}"),
            Note::Removal(name) => format!("{name}: its removal failed: {kind:?}"),
            Note::Another(name) => format!("{name}: another writer's entry stays: {kind:?}"),
            Note::Rewrite => format!("{RECORD}: its rewrite failed: {kind:?}"),
        }
    }
}

/// `noted` accepts a prefix from `NOTES` followed by an ASCII alphanumeric suffix starting with an uppercase letter. The
/// merge writes the note on another writer's entry with one kind, which [`state::replaced`]'s error has, so `noted` takes no
/// other one there.
fn noted(text: &str) -> bool {
    let kind = |name: &str| {
        let alphanumeric = name.bytes().all(|byte| byte.is_ascii_alphanumeric());
        name.starts_with(|first: char| first.is_ascii_uppercase()) && alphanumeric
    };
    let of = |note: &Note<'_>| match note {
        Note::Another(_) => text == note.text(&io::ErrorKind::Other),
        _ => (text.strip_prefix(note.text(&Unnamed).as_str())).is_some_and(kind),
    };
    NOTES.iter().any(of)
}

fn cleared(state: &Path, remove: &mut Remove<'_>) -> Result<(), String> {
    let stands = |name: &String| match std::fs::symlink_metadata(state.join(name)) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    };
    // An entry at a name aside of this process would refuse the merge's own removals, and it can be the only link of a
    // file that an earlier process of this number took there and did not return.
    for name in &[RECORD, SAMPLES].map(state::aside_name) {
        if stands(name)?.is_some() {
            return Err(state::left_aside(name));
        }
    }
    let staged = [RECORD, SAMPLES].map(|name| [format!("{name}.tmp"), name.to_owned()]);
    let names: Vec<String> = staged.into_iter().flatten().collect();
    for name in &names {
        if stands(name)?.is_some_and(|meta| !meta.is_file()) {
            return Err(format!("{name}: no regular file"));
        }
    }
    for name in &names {
        remove(state, name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    }
    Ok(())
}

/// `retired` removes from `name` in `dir` each file of `held` that it finds there, the newest first, and no other
/// entry. `held` are the files that this merge's publications under `name` handed back. Each removal goes
/// through [`state::unlinked`], by device and inode and under the limit that its doc states. Where `retired`
/// removed no file of `held`, it makes one further sync of `dir`, since the publication's rename may have no sync
/// behind it. Where `held` is empty no publication handed a file back, or the samples file that one handed back has no
/// link left, and `retired` removes nothing. An entry that then stands at the name is one whose writer the merge
/// cannot tell, and `retired` returns an error of kind
/// `AlreadyExists` for it.
///
/// Returns the errors it met. Where another writer's entry stands at the name, which stays there, the first is
/// the error that [`state::replaced`] reads true for. The error of the further sync follows it, or that of the sync
/// behind the return of an entry that a removal took aside, in the further sync's place. A removal that fails
/// otherwise ends the retirement, with its error alone.
///
/// Limit: a sync that passes does not certify what an earlier failed sync of `dir` covered, so a second retirement that
/// finds the name vacant returns no error for a removal that a crash can still undo.
pub(crate) fn retired(dir: &Path, name: &str, held: &[File]) -> Vec<io::Error> {
    if held.is_empty() {
        return match std::fs::symlink_metadata(dir.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(error) => vec![error],
            Ok(_) => vec![io::Error::from(io::ErrorKind::AlreadyExists)],
        };
    }
    let (mut another, mut unsynced, mut removed) = (None, None, false);
    for file in held.iter().rev() {
        match state::unlinked(dir, name, file) {
            Ok(true) => (another, unsynced, removed) = (None, None, true),
            Ok(false) => {}
            Err(error) if state::replaced(&error) => another = Some(error),
            Err(error) if state::restored_unsynced(&error) => {
                (another, unsynced) = (Some(state::another(dir, name)), Some(error));
            }
            Err(error) => return vec![error],
        }
    }
    if !removed && unsynced.is_none() {
        unsynced = state::sync_directory(dir).err();
    }
    another.into_iter().chain(unsynced).collect()
}

pub(crate) struct Effects<'e> {
    /// `built` returns the merge executable's SHA-256 on success.
    pub(crate) built: &'e dyn Fn() -> io::Result<String>,
    pub(crate) placed: &'e dyn Fn(&Path) -> io::Result<(u64, u64)>,
    pub(crate) lock: &'e mut dyn FnMut(&Path) -> io::Result<OwnerLock>,
    pub(crate) publish: &'e mut Publish<'e>,
    /// `remove` removes an earlier merge's files by their names, ahead of the first publication.
    pub(crate) remove: &'e mut Remove<'e>,
    /// `retire` removes a file that this merge published, as [`retired`] does.
    pub(crate) retire: &'e mut Retire<'e>,
    pub(crate) told: &'e mut dyn FnMut(&str),
}

struct Closing<'c, 'e> {
    given: &'c Given,
    state: &'c Path,
    publish: &'c mut Publish<'e>,
    retire: &'c mut Retire<'e>,
    /// The files that the publications of the record and of the samples handed back, the oldest first. Behind a removal
    /// of its own `samples` keeps the files that still have a link.
    records: Vec<File>,
    samples: Vec<File>,
    /// The record prepared for standard output. Behind the last publication it gains the notes of the removals
    /// that failed or that left another writer's entry, unless its refusal states the record limit in the place
    /// of its causes.
    written: Value,
    /// The line `put` last prepared: handed to `publish`, or held back while `foreign` is set. `stands`
    /// compares the stored file with it.
    sent: String,
    why: Vec<String>,
    left: Vec<String>,
    unstated: bool,
    /// Set once a write of the record, the look ahead of a further one or its removal finds an entry that the
    /// merge did not write, or that look fails. It is never cleared, and `put` publishes nothing while it is set.
    foreign: bool,
    /// Set once a record that names the merge's samples file by its digest was handed to `publish`.
    named: bool,
    /// Set where the last retraction skipped the samples' removal, since such a record may stand.
    kept: bool,
}

impl Closing<'_, '_> {
    /// `discard` retires the merge's files at `name`, notes each error and returns whether it met none: no entry then
    /// stood at the name, and the removal of the merge's own is synced.
    fn discard(&mut self, name: &str) -> bool {
        let held = match name == RECORD {
            true => &self.records,
            false => &self.samples,
        };
        let errors = (self.retire)(self.state, name, held);
        // The volume gets the blocks of an unlinked file back at its last close, and the next record can need them, so the
        // samples' go where their count of links reads zero, and an unread count keeps them. A file that another writer's
        // entry replaced stays for the next look at the name. The files of the record are small, and the look ahead of its
        // next write compares with them.
        if name == SAMPLES && !errors.first().is_some_and(state::replaced) {
            let unlinked = |file: &File| file.metadata().is_ok_and(|meta| meta.nlink() == 0);
            self.samples.retain(|file| !unlinked(file));
        }
        for error in &errors {
            let note = match state::replaced(error) {
                true => Note::Another(name),
                false => Note::Removal(name),
            };
            self.left.push(note.text(&error.kind()));
        }
        self.foreign |= name == RECORD && errors.first().is_some_and(state::replaced);
        errors.is_empty()
    }

    fn refusal(&self) -> String {
        if self.unstated {
            let limit = state::TEXT_LIMIT;
            return format!(
                "the run's {RECORD} would hold more than {limit} bytes with the causes of its refusal, which are left out"
            );
        }
        [self.why.as_slice(), self.left.as_slice()]
            .concat()
            .join("; ")
    }

    fn unitless(&mut self) -> String {
        let refusal = Some(self.refusal());
        let phases = Value::Array(Vec::new());
        self.written = record(self.given, &[], phases, (None, refusal));
        format!("{}\n", self.written)
    }

    fn put(&mut self) -> io::Result<()> {
        let mut line = format!("{}\n", self.written);
        if line.len() > state::TEXT_LIMIT {
            if !self.written["samples_sha256"].is_null() {
                self.discard(SAMPLES);
            }
            let limit = state::TEXT_LIMIT;
            self.why.push(format!(
                "the run's {RECORD} would hold more than {limit} bytes"
            ));
            line = self.unitless();
            if line.len() > state::TEXT_LIMIT {
                self.unstated = true;
                line = self.unitless();
            }
        }
        self.sent = line;
        if self.foreign {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        if let Err(another) = self.vacant_or_held() {
            self.foreign = true;
            return Err(another);
        }
        self.named |= !self.written["samples_sha256"].is_null();
        let (wrote, put) = (self.publish)(self.state, RECORD, self.sent.as_bytes());
        self.records.extend(wrote);
        let foreign = |error: &io::Error| state::foreign_staging(error) || state::replaced(error);
        self.foreign = put.as_ref().is_err_and(foreign);
        put
    }

    /// `vacant_or_held` returns `Ok` where the record's name is vacant or holds a file that a write of the record
    /// handed back, and where none handed one back, since the merge then has nothing to compare the entry with.
    fn vacant_or_held(&self) -> io::Result<()> {
        let path = self.state.join(RECORD);
        let mut looked = Ok(());
        for file in &self.records {
            looked = state::installed(&path, file);
            let kind = looked.as_ref().err().map(io::Error::kind);
            if matches!(kind, None | Some(io::ErrorKind::NotFound)) {
                return Ok(());
            }
        }
        looked
    }

    fn stands(&self) -> bool {
        let read = read_text(self.state, RECORD);
        read.is_ok_and(|read| read.as_deref() == Some(self.sent.as_bytes()))
    }

    fn retract(&mut self, failure: String) {
        self.why.push(failure);
        self.written["samples_sha256"] = Value::Null;
        self.written["exit"] = 1.into();
        self.written["refusal"] = self.refusal().into();
        // The removal behind a rewrite that found another writer's entry at the record's name names that entry. A look that
        // failed and an entry at the staging name are named by nothing else.
        let known = self.foreign;
        let rewrite = self.put();
        if let Err(error) = &rewrite
            && (self.foreign && !known && !state::replaced(error))
        {
            self.left.push(Note::Rewrite.text(&error.kind()));
        }
        let rewritten = rewrite.is_ok();
        // The samples go only where no record can name them: behind the record of exit 1, written and synced, or behind
        // the removal of the merge's own record. Another file at the record's name can be a copy of that record, and a
        // write or a removal whose sync failed leaves either record behind a crash. Limit: a writer that puts such a copy
        // at the record's name between that act and the samples' removal is not seen.
        let unnamed = rewritten || self.discard(RECORD);
        let left = unnamed && !self.discard(SAMPLES);
        self.kept = !unnamed && self.named;
        self.written["refusal"] = self.refusal().into();
        if rewritten
            && left
            && let Err(error) = self.put()
        {
            let kind = error.kind();
            let note = match state::replaced(&error) {
                true => Note::Another(RECORD),
                false => Note::Rewrite,
            };
            self.left.push(note.text(&kind));
            self.written["refusal"] = self.refusal().into();
        }
    }
}

pub(crate) fn command(
    var: &dyn Fn(&str) -> Option<OsString>,
    out: &mut impl Write,
    effects: Effects<'_>,
) -> i32 {
    let Effects {
        built,
        placed,
        lock,
        publish,
        remove,
        retire,
        told,
    } = effects;
    let given = match given(var) {
        Ok(given) => given,
        Err(why) => return usage(&why),
    };
    // SAFETY: The `geteuid` contract permits an unconditional call.
    let user = unsafe { libc::geteuid() };
    let read = std::cell::OnceCell::new();
    let digest = || {
        let digest = read.get_or_init(|| {
            let failed = |error: io::Error| error.kind();
            built().map_err(failed)
        });
        let failed = |kind| format!("the executable that runs the merge: {kind:?}");
        digest.clone().map_err(failed)
    };
    if let Err(why) = prepared(&given, user, placed, &digest) {
        return usage(&why);
    }
    let _said = super::said::Deferred::begin();
    let lock = match lock(&given.state) {
        Ok(lock) => lock,
        Err(error) => {
            return usage(&format!(
                "KESTRIKE_CELL_STATE: the owner lock: {:?}",
                error.kind()
            ));
        }
    };
    let held = super::binding::held_state(&lock);
    if let Err(why) = unmarked(&held, placed, &digest).and_then(|()| cleared(&held, remove)) {
        return usage(&why);
    }
    let ruled = (given.units.iter().enumerate())
        .try_for_each(|(k, dir)| entry_rule(dir, user).map_err(named(k, dir)));
    let read = ruled.and_then(|()| digest()).map_err(unlisted);
    let read = read.and_then(|digest| read_units(&given, FILE_LIMIT, &digest));
    let (listed, outcome) = match read {
        Ok((locks, units)) => {
            let checked = apart(&units).and_then(|()| in_step(&units));
            let outcome = checked.and_then(|()| Ok((merged(&units, FILE_LIMIT)?, summed(&units)?)));
            drop(locks);
            let listed = units.into_iter().map(|unit| unit.listed);
            (listed.collect(), outcome)
        }
        Err((why, refused)) => (refused, Err(why)),
    };
    let listed: Vec<&Listed> = listed.iter().collect();
    let mut closing = Closing {
        given: &given,
        state: &held,
        publish,
        retire,
        records: Vec::new(),
        samples: Vec::new(),
        written: Value::Null,
        sent: String::new(),
        why: Vec::new(),
        left: Vec::new(),
        unstated: false,
        foreign: false,
        named: false,
        kept: false,
    };
    let (phases, samples_sha256) = match outcome {
        Ok((text, phases)) => {
            let (wrote, published) = (closing.publish)(&held, SAMPLES, text.as_bytes());
            closing.samples.extend(wrote);
            match published {
                Ok(()) => (phases, Some(sha256_of(text.as_bytes()))),
                Err(error) => {
                    closing.discard(SAMPLES);
                    closing.why.push(Note::Put(SAMPLES).text(&error.kind()));
                    (phases, None)
                }
            }
        }
        Err(why) => {
            closing.why.push(why);
            (Value::Array(Vec::new()), None)
        }
    };
    let refusal = (!closing.why.is_empty()).then(|| closing.refusal());
    closing.written = record(&given, &listed, phases, (samples_sha256, refusal));
    let first = closing.put();
    if let Err(error) = first {
        closing.retract(Note::Put(RECORD).text(&error.kind()));
    }
    let mut unprinted = None;
    if let Err(error) = tagged(out, "RECORD", &closing.written.to_string()) {
        let failure = Note::Print.text(&error.kind());
        let refused = closing.written["exit"] == 1 && closing.stands();
        if !refused {
            closing.retract(failure.clone());
        }
        unprinted = Some(failure);
    }
    drop(lock);
    let notes = unprinted.iter().chain(&closing.left);
    notes.for_each(|note| told(note));
    if closing.kept {
        told(&format!(
            "{SAMPLES}: its removal is skipped, since a {RECORD} that names it may stand"
        ));
    }
    i32::from(closing.written["exit"] != 0)
}

/// `writable` returns `Ok` for a descriptor open for writing. The merge checks standard output before reading its variables or touching the run directory. If printing `RECORD` would fail with `EBADF`, the merge leaves the directory unchanged.
pub(crate) fn writable(descriptor: libc::c_int) -> Result<(), String> {
    // SAFETY: `F_GETFL` reads the status flags of `descriptor` and takes no memory.
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
    match flags {
        -1 => Err(format!(
            "standard output is unread: {}",
            io::Error::last_os_error()
        )),
        flags if matches!(flags & libc::O_ACCMODE, libc::O_WRONLY | libc::O_RDWR) => Ok(()),
        _ => Err("standard output is not open for writing".to_owned()),
    }
}

/// The merge of one run's units; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell's run: the state directories of its measure units and the KESTRIKE_CELL_* variables of the merge's usage text"]
fn merge() {
    run();
}

pub(crate) fn run() -> ! {
    super::said::entered();
    let ready = super::tools::limits_as_errors().and_then(|()| writable(libc::STDOUT_FILENO));
    if let Err(why) = ready {
        std::process::exit(usage(&why));
    }
    std::process::exit(command(
        &|name| std::env::var_os(name),
        &mut Printed,
        Effects {
            built: &built,
            placed: &identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::published,
            remove: &mut state::remove,
            retire: &mut retired,
            told: &mut told,
        },
    ));
}
