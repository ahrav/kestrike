//! The ignored `merge` case combines the files of one run's units. Each unit corresponds to one `measure` command. Only a successful merge produces `cell-samples`, which contains the common header, one span per phase from the earliest `begin_us` to the latest `end_us`, and all units' rows in `KESTRIKE_CELL_UNITS` order. For each phase, `cell-record` reports `rows`, `hit_bytes` and acknowledged `fill_bytes` per unit and in total.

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
use super::inputs::{CLASSES, MAX_RECORD, Reader, SEED_LIMIT, node_name};
use super::measure::{PATTERN_BYTES, arena_pages, settled, share_ppm, state_rule, tagged};
use super::owner::FORM;
use super::phases::WORDS;
use super::record::{IDENTITY, RECORD, SAMPLES};
use super::samples::{FILE_LIMIT, LINE_LIMIT, header_line};
use super::shape::{DRY_BACKING, Values, budgeted, granted};
use super::state;
use super::tape::Header;
use super::tools::sha256_of;
use crate::storage::geometry::OBJECT_LIMIT;
use crate::storage::os::HugepageSize;
use crate::storage::{IO_UNIT, MAX_CPUS, MAX_READ_AHEAD};

pub(crate) const USAGE: &str = "\
merge: the samples of N measure units of one run, merged into one samples file and one record of the run.
A unit is one measure command of the N, each on a device, a state directory and an owner CPU of its own and
stepped by its starter through KESTRIKE_CELL_STEP. Run the ignored case behind the units, as the user that owns
the run's directory:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::merge::merge --nocapture
Required variables:
  KESTRIKE_CELL_STATE          the run's directory, an absolute path whose last name is no symbolic link, with
                               or without a trailing / or /.: mode 0700, owned by the command's user,
                               outside /run, none of the units' directories by device and inode, holding
                               no cell-identity, which every unit's directory holds, and no cell-record
                               but a merge's; each missing level is made with mode 0700
  KESTRIKE_CELL_UNITS          the units' state directories, 1 to 64 absolute paths joined by ':', each once,
                               no two of them one directory by device and inode, and each with a last name
                               that is no symbolic link, with or without a trailing / or /.
Optional:
  KESTRIKE_CELL_GENERATOR_PPM  the bound on each unit's generator share in parts per million, 1 to 1000000;
                               250000 where unset
The merge first removes every cell-record and cell-samples that stands in the run's directory, with the
staging file an interrupted merge left beside each, behind a check
that both are regular files or absent. The two files are published one behind the other: a merge that ends
between them leaves a cell-samples with no cell-record, which the next merge removes. A cell-record that stands
in the run's directory is a merge's where it is one line of the form the merge writes, a JSON object of the
merge's seventeen keys, in at most 1048576 bytes, each key with a value of the JSON type the merge writes: exit 0
beside a samples_sha256 of 64 lowercase hexadecimal digits, a refusal of null, one unit or more and the five
phases in order, or exit 1 beside a refusal, a samples_sha256 of null and the five phases or none; a bound_ppm
of 1 to 1000000; and run, cycle, kind, class, seed, commit and the three digests stated where a unit stands
and null where none does, with a shape and phases only beside a unit. With any other cell-record the run's
directory is refused and nothing in it is removed. The merge writes no cell-record above that length: a run whose record would pass it
is refused with a record that states no unit, and where that record would pass it too, with one whose refusal
states the limit in the place of its causes.
The merge tells an earlier merge's files from a unit's by that record alone. It holds the owner lock of
the run's directory, under which it checks for cell-identity and the cell-record again ahead of the first
removal, and of each unit
whose cell-record stands, and reads each unit's cell-record, cell-identity and cell-samples
once each, through one descriptor. A unit's samples file holds the header its record names and the five phases in
order, and the units' files and the merged file stand in memory together: at most about 16 GiB.
It refuses, naming the unit: a unit's directory that is no directory of mode 0700 owned by the command's user
or whose owner lock is held; a record, identity or samples file
that is missing, of another form or not the form the measure command writes: a record and an identity hold each
key the measure command writes, of the JSON type it writes, and no other key; a record whose exit is not 0, or
is 0 beside a cut, teardown, unstopped, release, judge, limit or unsynced mark, with no kernel_read, or beside a
hit counted under gets_reported_from_draining; an executable_sha256, tools_sha256, wc_manifest_sha256 or
samples_sha256 that is not 64 lowercase hexadecimal digits; a seed of 16777216 or
more; a shape with a read_ops or a metadata_commands of 0, read and receive pools whose counts pass 32 bits,
pools whose records take more than 268435456 bytes or whose backing takes more than 34359738368 bytes, the
input check's two byte bounds, a
table_depth below 8 or above the 192 commands that the driver's default I/O queue of 256 entries holds,
read_commands of 0, read_commands, metadata_commands and the rig's 2 reservation commands that together reach
table_depth, a read_ahead above the build's limit, or a buffer_bytes that is no power of two from 8192 to
2097152; a samples file longer than 8 GiB; a
samples file whose SHA-256 is not its record's samples_sha256, or that lacks its record's header or the five
phases in order, or holds a line above 4096 bytes, a get under load or refill, a fill under load that is not
acknowledged, a load with no fill or a row of more than 536870912 bytes, the object limit; a generator of null,
one whose
share_ppm is not the quotient of its other members or whose span_us and hit_bytes are not the saturation's in
the unit's samples file, one whose hit_bytes is the largest 64-bit count, or is 0 beside compared_bytes above 0
or above 0 beside compared_bytes of 0, or a share_ppm at or above the bound; an owner CPU at or past the driver's
lcore bound or a recovery count of 0 or of 1024, the CPU set's capacity, or more; hugepages with an arena of 0,
above the unit's share or above 16384 pages, the 32 GiB that the measure command's pools may take, a share
above its free count, or beside a stated shape an arena of another page count than that shape's pools take; an identity whose serial the build's rule refuses or whose namespace is not letters and
digits alone. The serial's rule in a build of the commit that holds this file: 1 to 20 printable ASCII
characters with no space and no =, or a volume ID (vol or vol- and hexadecimal digits). In a build of the start
commit, whose measure command has the EBS kind alone: a volume ID. It also refuses:
units that differ in form, run,
cycle, kind, class, seed, commit, executable_sha256, tools_sha256, workload_sha256 or the six members of shape;
units whose identities state different bytes;
units whose loads differ in rows or in filled bytes, which one seed and one workload make alike; two
units of one
device (a namespace in common, or a serial in common, which under the kinds ebs and hdd is a volume ID read
alike with and without its - and under every other kind the text as stated) or of one owner CPU
(cpus.owner); hugepages set in one unit and not
another, shares that differ, or shares that sum past the most free pages a unit read; units not in step, where
one unit begins a phase before another unit ended the phase ahead of it; and a merged file that would pass
8 GiB.
The merge compares what the units' records and identities state (the compared keys, the bytes, the devices, the
owner CPUs and the hugepages) ahead of the read of any samples file, and the record of such a refusal states
the units; the loads and the steps are compared behind that read.
The merged cell-samples holds the units' common header, each phase once with the earliest begin_us, for restart
and refill the least command_us, and the latest end_us, and each unit's rows in the order of KESTRIKE_CELL_UNITS.
The run's cell-record holds the compared keys, shape as unit 1 read it; each unit's state, serial, namespace,
cpus, samples_sha256, shape_sha256, generator and hugepages; for each phase and unit begin_us, end_us, rows,
hit_bytes (gets that hit) and
fill_bytes (fills acknowledged), with their sums; bound_ppm; the merged file's samples_sha256; refusal; and exit.
The merge reads no boot and no device: the operator hands it the directories of one run and keeps them stable
from the units' runs to the merge, and the merge holds no defence against a directory replaced in between. Every
unit ran on one host in one boot and read one monotonic clock; the operator holds the units to that, and the
merge compares their readings as they stand. No
judge runs on the merged file.
Exit 0: the merged cell-samples and the run's cell-record of exit 0 stand and RECORD is printed. Exit 1: a
refusal, a write that failed or a print of RECORD that failed; the cell-record that stands reads exit 1 with
its refusal and a samples_sha256 of null, and no cell-samples stands, but for two cases stated below: a record
of exit 0 that can be neither written again nor removed, and a samples file whose removal fails. Behind a
record's write that failed, or
a print of RECORD that failed, the merge writes the record again
with exit 1, or removes it, before it removes the samples
file; the record written again holds the refusal the first one held, then the failure, or the limit in the
place of both where its causes are left out; a removal that
fails is named on standard error and, where RECORD is printed and states its causes, in the printed refusal,
and its file may stand. A record of exit 1 that
stands as the merge wrote it, read back at the failed print, stays as it was written. The lines of an exit 1
on standard error are written behind the release of the run's lock, with the record and the samples file as they
then stay. Where
the record was
written again and the samples file's removal then fails, the merge writes the record once more with that
refusal. Where the failed record can be neither written again nor removed, it stands as the failed write or
the failed print left it, a record of exit 0 among the cases, the samples file stays beside it, and the
command ends with exit 1 and names the record's failed removal on standard error; where the record that then
stands is the one written again, whose write failed behind its rename, the merge tries the samples file's
removal as well. Exit 2: this text, for a
variable, the run's directory, a unit's directory whose device and inode are unread for another reason than a
missing directory, two units of one directory, the run's owner lock or the removal of an earlier file.";

const UNITS_MAX: usize = 64;
pub(crate) const BOUND_PPM: u64 = 250_000;
const COMPARED: [&str; 11] = [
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
    "shape",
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

pub(crate) fn given(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Given, String> {
    let reader = Reader(var);
    let plain = |path: &PathBuf| !path.components().any(|part| part == Component::ParentDir);
    let state = reader.path("STATE")?;
    Reader::held("STATE", plain(&state))?;
    let units: Vec<PathBuf> = reader
        .text("UNITS")?
        .split(':')
        .map(PathBuf::from)
        .collect();
    let mut seen = HashSet::new();
    let once = |unit: &PathBuf| unit.is_absolute() && plain(unit) && seen.insert(unit.clone());
    let listed = (1..=UNITS_MAX).contains(&units.len()) && units.iter().all(once);
    Reader::held("UNITS", listed)?;
    let bound_ppm = match reader.set("GENERATOR_PPM")? {
        Some(_) => reader.number("GENERATOR_PPM")?,
        None => BOUND_PPM,
    };
    Reader::held("GENERATOR_PPM", (1..=1_000_000).contains(&bound_ppm))?;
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
        "get" => matches!(outcome, "hit" | "miss" | "refused" | "error"),
        "fill" => matches!(outcome, "acked" | "refused" | "error"),
        _ => false,
    };
    (known && bytes > 0).then_some((op, outcome, bytes))
}

fn opening(line: &str, phase: &str) -> Option<(u64, Option<u64>)> {
    let head = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
    let rest = line.strip_prefix(head.as_str())?.strip_suffix('}')?;
    match phase {
        "restart" | "refill" => {
            let (begin, command) = rest.split_once(",\"command_us\":")?;
            Some((number(begin)?, Some(number(command)?)))
        }
        _ => Some((number(rest)?, None)),
    }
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
    let mut parts = Vec::with_capacity(WORDS.len());
    for phase in WORDS {
        let unread = || format!("the samples file holds no whole {phase} in its place");
        let (_, line) = lines.next().ok_or_else(unread)?;
        let (begin_us, command_us) = opening(line, phase).ok_or_else(unread)?;
        let (from, mut rows, mut hit_bytes, mut fill_bytes) = (lines.at, 0u64, 0u64, 0u64);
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
                ("get", "hit") => hit_bytes = summed(hit_bytes)?,
                ("fill", "acked") => fill_bytes = summed(fill_bytes)?,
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
            lines: from..until,
        });
    }
    match lines.at == text.len() {
        true => Ok(parts),
        false => Err("the samples file holds bytes behind the refill".to_owned()),
    }
}

/// A unit as its record and identity state it, read ahead of its samples file.
pub(crate) struct Stated {
    pub(crate) dir: PathBuf,
    pub(crate) record: Value,
    pub(crate) serial: String,
    pub(crate) namespace: String,
    bytes: u64,
    owner: u64,
    hugepages: Option<(u64, u64)>,
}

/// A unit's samples file, read whole and held to its record's digest, header and saturation.
pub(crate) struct Unit {
    pub(crate) dir: PathBuf,
    pub(crate) parts: Vec<Part>,
    text: String,
}

fn canonical(bytes: Option<Vec<u8>>, name: &str) -> Result<Value, String> {
    let bytes = bytes.ok_or_else(|| format!("no {name}"))?;
    let other = || format!("{name} is not of the form the measure command writes");
    let text = String::from_utf8(bytes).map_err(|_| other())?;
    let value: Value =
        serde_json::from_str(text.strip_suffix('\n').ok_or_else(other)?).map_err(|_| other())?;
    let formed = value.is_object() && format!("{value}\n") == text;
    match (formed, value["form"].as_u64()) {
        (false, _) => Err(other()),
        (true, Some(FORM)) => Ok(value),
        (true, _) => Err(format!("{name} is of another form")),
    }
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

/// [`head`] returns a unit as stated beside its samples file, opened and unread, and the header, span and hit bytes that its record states of that file.
struct Head {
    stated: Stated,
    header: String,
    span_us: u64,
    hit_bytes: u64,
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
fn marked<'de, D: serde::Deserializer<'de>>(source: D) -> Result<Option<String>, D::Error> {
    String::deserialize(source).map(Some)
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
    restart: Keyed<Count>,
    refill: Keyed<Count>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shaped {
    read_ops: u32,
    read_commands: u32,
    read_ahead: u8,
    buffer_bytes: u32,
    table_depth: u16,
    metadata_commands: u32,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Owned {
    owner: u64,
    recovery: u64,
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
struct Generated {
    pattern_bytes: u64,
    pattern_us: u64,
    hit_bytes: u64,
    compared_bytes: u64,
    span_us: u64,
    share_ppm: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pages {
    share: u64,
    arena: u64,
    free: u64,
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
    io: Option<Map<String, Value>>,
    #[serde(deserialize_with = "stated")]
    shape: Option<Keyed<Shaped>>,
    cpus: Keyed<Owned>,
    warm: Keyed<Warmed>,
    #[serde(deserialize_with = "stated")]
    generator: Option<Keyed<Generated>>,
    #[serde(deserialize_with = "stated")]
    hugepages: Option<Keyed<Pages>>,
    opens: Vec<Value>,
    gets_reported_from_draining: Keyed<Drained>,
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

impl Shaped {
    fn values(&self) -> Values {
        Values {
            read_ops: self.read_ops,
            read_commands: self.read_commands,
            read_ahead: self.read_ahead,
            buffer_bytes: self.buffer_bytes,
            table_depth: self.table_depth,
            metadata_commands: self.metadata_commands,
        }
    }

    /// The pages of 2 MiB that the arena of this shape's pools takes, by the rule the measure command's hugepage check takes them.
    fn arena_pages(&self) -> Option<u64> {
        let pools = self.values().pools().and_then(Result::ok)?;
        Some(arena_pages(&pools))
    }

    fn attachable(&self) -> bool {
        let values = self.values();
        let depth = u32::from(self.table_depth);
        let pools = values.pools().and_then(Result::ok);
        let pooled = pools.is_some_and(|pools| budgeted(&pools).is_ok());
        let chunk = crate::storage::test_volume_with(IO_UNIT, 1, 1)
            .record
            .chunk_len;
        let table = granted(IO_UNIT as u64, &values).is_ok_and(|granted| depth <= granted.depth);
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
            && pooled
            && self.buffer_bytes.is_multiple_of(chunk)
            && depth >= TICK.submit_burst.max(TICK.terminal_burst)
            && table
            && shares
            && self.read_ahead <= MAX_READ_AHEAD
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
            &drained.load,
            &drained.steady,
            &drained.saturation,
            &drained.restart,
            &drained.refill,
        ];
        marks.iter().any(|mark| mark.is_some())
            || self.kernel_read.is_none()
            || phases.iter().any(|Keyed(count)| count.hit > 0)
    }

    fn header(&self) -> Option<String> {
        let ruled = Reader(&|_| Some(OsString::from(&self.run))).run().is_ok();
        let digest = |stated: &Option<String>| stated.as_deref().is_some_and(|text| hex(text, 64));
        let shaped = |Keyed(shape): &Keyed<Shaped>| hex(&shape.sha256, 64) && shape.attachable();
        let header = Header {
            kind: self.kind.clone(),
            seed: self.seed,
            workload_sha256: self.workload_sha256.clone(),
        };
        let held = ruled
            && header.formed()
            && self.seed < SEED_LIMIT
            && CLASSES.contains(&self.class.as_str())
            && hex(&self.commit, 40)
            && [
                &self.samples_sha256,
                &self.executable_sha256,
                &self.tools_sha256,
                &self.wc_manifest_sha256,
            ]
            .into_iter()
            .all(digest)
            && self.shape.as_ref().is_none_or(shaped);
        held.then(|| header_line(&header, &self.run))
    }
}

fn head(dir: &Path, bound_ppm: u64) -> Result<Head, String> {
    let other = |name: &str| format!("{name} is not of the form the measure command writes");
    let record = read_json(dir, RECORD)?;
    let read = Record::deserialize(&record).map_err(|_| other(RECORD))?;
    if read.exit != 0 {
        return Err(format!("{RECORD} reads exit {}", read.exit));
    }
    if read.failed() {
        return Err(format!("{RECORD} reads exit 0 beside a failure"));
    }
    let header = read.header().ok_or_else(|| other(RECORD))?;
    let Some(Keyed(generator)) = &read.generator else {
        return Err(format!("{RECORD} reads a generator of null"));
    };
    let (hit_bytes, compared_bytes) = (generator.hit_bytes, generator.compared_bytes);
    if hit_bytes == u64::MAX || (hit_bytes == 0) != (compared_bytes == 0) {
        return Err(format!(
            "{RECORD} holds a generator of hit_bytes or compared_bytes the measure command never states"
        ));
    }
    let share = generator.share_ppm;
    let stated = generator.pattern_bytes == PATTERN_BYTES as u64
        && generator.pattern_us > 0
        && compared_bytes >= hit_bytes
        && share_ppm(compared_bytes, generator.pattern_us, generator.span_us) == Some(share);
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
    let hugepages = match &read.hugepages {
        None => None,
        Some(Keyed(pages))
            if 1 <= pages.arena
                && pages.arena <= ARENA_PAGES_MAX
                && pages.arena <= pages.share
                && pages.share <= pages.free =>
        {
            Some((pages.share, pages.free))
        }
        Some(_) => return Err(format!("{RECORD} holds hugepages of another form")),
    };
    let pooled = (read.shape.as_ref()).and_then(|Keyed(shape)| shape.arena_pages());
    if let (Some(Keyed(pages)), Some(pooled)) = (&read.hugepages, pooled)
        && pages.arena != pooled
    {
        return Err(format!(
            "{RECORD} holds hugepages with an arena of {} pages, and its shape's pools take {pooled}",
            pages.arena
        ));
    }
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
    let Keyed(Owned { owner, recovery }) = read.cpus;
    let device = serial_admitted(&identity.serial) && node_name(&identity.namespace);
    let owned =
        owner < u64::from(spdk_sys::RTE_MAX_LCORE) && (1..MAX_CPUS as u64).contains(&recovery);
    if !(device && owned) {
        return Err(format!(
            "{IDENTITY} or {RECORD} names no device or owner CPU"
        ));
    }
    let span_us = generator.span_us;
    let stated = Stated {
        dir: dir.to_owned(),
        record,
        serial: identity.serial,
        namespace: identity.namespace,
        bytes: identity.bytes,
        owner,
        hugepages,
    };
    let (file, len) = opened(dir)?;
    Ok(Head {
        stated,
        header,
        span_us,
        hit_bytes,
        file,
        len,
    })
}

fn unit(head: Head) -> Result<(Stated, Unit), String> {
    let Head {
        stated,
        header,
        span_us,
        hit_bytes,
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
        || Some(sha256_of(&bytes).as_str()) != stated.record["samples_sha256"].as_str()
    {
        return Err(format!(
            "{SAMPLES} is not the file its record's samples_sha256 names"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{SAMPLES} is no UTF-8"))?;
    let parts = parts(&text, &header)?;
    if parts[LOAD].rows == 0 {
        return Err("the samples file's load holds no fill".to_owned());
    }
    let saturation = &parts[SATURATION];
    let read = (
        saturation.end_us - saturation.begin_us,
        saturation.hit_bytes,
    );
    if (span_us, hit_bytes) != read {
        return Err(format!(
            "{RECORD} holds a generator of another span_us or hit_bytes than its samples' saturation"
        ));
    }
    let dir = stated.dir.clone();
    Ok((stated, Unit { dir, parts, text }))
}

fn named(k: usize, dir: &Path) -> impl Fn(String) -> String + '_ {
    move |why| format!("unit {} {}: {why}", k + 1, dir.display())
}

fn passes(limit: u64) -> String {
    format!("the merged file would pass {limit} bytes")
}

/// `heads` takes each unit's owner lock and reads its record and identity, in the units' order, and holds the samples files' lengths to `limit`, each and together.
fn heads(given: &Given, limit: u64) -> Result<(Vec<OwnerLock>, Vec<Head>), String> {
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
        locks.push(lock);
        let head = head(dir, given.bound_ppm).map_err(named(k, dir))?;
        if head.len > limit {
            let over = format!(
                "{SAMPLES} holds {} bytes, above a samples file's limit of {limit}",
                head.len
            );
            return Err(named(k, dir)(over));
        }
        heads.push(head);
    }
    let lines = WORDS.len() as u64 * PHASE_LINES_MAX;
    let rows = |head: &Head| {
        head.len
            .saturating_sub(head.header.len() as u64 + 1 + lines)
    };
    if heads.iter().map(rows).fold(0, u64::saturating_add) > limit {
        return Err(passes(limit));
    }
    Ok((locks, heads))
}

/// A refusal of [`read_units`]. `stated` holds the units where the refusal compares what they state, and no unit where a unit's own record, identity or samples file was refused.
pub(crate) struct Unread {
    pub(crate) stated: Vec<Stated>,
    pub(crate) why: String,
}

impl Unread {
    fn unstated(why: String) -> Self {
        let stated = Vec::new();
        Self { stated, why }
    }
}

pub(crate) type Units = (Vec<OwnerLock>, Vec<Stated>, Vec<Unit>);

/// `read_units` reads every unit's record and identity, compares what they state through [`apart`] and only then reads the samples files.
pub(crate) fn read_units(given: &Given, limit: u64) -> Result<Units, Unread> {
    let (locks, heads) = heads(given, limit).map_err(Unread::unstated)?;
    if let Err(why) = apart(&heads) {
        let stated = heads.into_iter().map(|head| head.stated).collect();
        return Err(Unread { stated, why });
    }
    let (mut stated, mut units) = (Vec::new(), Vec::new());
    for (k, head) in heads.into_iter().enumerate() {
        let read = unit(head).map_err(named(k, &given.units[k]));
        let (told, unit) = read.map_err(Unread::unstated)?;
        stated.push(told);
        units.push(unit);
    }
    Ok((locks, stated, units))
}

fn membered(shape: &Value) -> Value {
    let mut members = shape.clone();
    if let Some(members) = members.as_object_mut() {
        members.remove("sha256");
    }
    members
}

const NO_UNIT: &str = "KESTRIKE_CELL_UNITS names no unit";

/// `apart` compares what the units' records and identities state, ahead of the read of any samples file: the compared keys, the identities' byte counts, a device or an owner CPU that two units hold, and the hugepage shares.
fn apart(heads: &[Head]) -> Result<(), String> {
    let units: Vec<&Stated> = heads.iter().map(|head| &head.stated).collect();
    let first = *units.first().ok_or(NO_UNIT)?;
    let differs = |unit: &Stated, key: &str| match key {
        "shape" => membered(&unit.record[key]) != membered(&first.record[key]),
        _ => unit.record[key] != first.record[key],
    };
    for (k, unit) in units.iter().enumerate().skip(1) {
        if let Some(key) = COMPARED.iter().find(|&&key| differs(unit, key)) {
            return Err(named(k, &unit.dir)(format!("differs from unit 1 in {key}")));
        }
        if unit.bytes != first.bytes {
            return Err(named(k, &unit.dir)(format!(
                "its identity states {} bytes, and unit 1's {}",
                unit.bytes, first.bytes
            )));
        }
    }
    let volume = VOLUME_KINDS
        .iter()
        .any(|kind| first.record["kind"] == *kind);
    let serial = |unit: &&Stated| match volume {
        true => serial_normal(&unit.serial),
        false => unit.serial.clone(),
    };
    let serials: Vec<String> = units.iter().map(serial).collect();
    for (k, unit) in units.iter().enumerate() {
        for (j, other) in units.iter().enumerate().take(k) {
            let one = serials[j] == serials[k] || unit.namespace == other.namespace;
            let (j, k) = (j + 1, k + 1);
            if one {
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
    let set = first.hugepages.map(|(share, _)| share);
    if let Some(k) = units
        .iter()
        .position(|unit| unit.hugepages.map(|(share, _)| share) != set)
    {
        let why = "hugepages set in one unit and not another, or shares that differ";
        return Err(named(k, &units[k].dir)(why.to_owned()));
    }
    let most = units
        .iter()
        .filter_map(|unit| unit.hugepages.map(|(_, free)| free))
        .max();
    if let (Some(share), Some(most)) = (set, most) {
        let summed = share.checked_mul(units.len() as u64);
        if summed.is_none_or(|summed| summed > most) {
            return Err(format!(
                "the {} shares of {share} pages pass the most free pages a unit read, {most}",
                units.len()
            ));
        }
    }
    Ok(())
}

/// One seed and one workload make the units' loads alike: `loaded` refuses a unit whose load differs from unit 1's in rows or in filled bytes.
pub(crate) fn loaded(units: &[Unit]) -> Result<(), String> {
    let first = units.first().ok_or(NO_UNIT)?;
    let load = |unit: &Unit| (unit.parts[LOAD].rows, unit.parts[LOAD].fill_bytes);
    let (first_rows, first_bytes) = load(first);
    for (k, unit) in units.iter().enumerate().skip(1) {
        let (rows, bytes) = load(unit);
        if (rows, bytes) != (first_rows, first_bytes) {
            return Err(named(k, &unit.dir)(format!(
                "its load holds {rows} fills of {bytes} bytes, and unit 1's {first_rows} fills of {first_bytes} bytes"
            )));
        }
    }
    Ok(())
}

pub(crate) fn in_step(units: &[Unit]) -> Result<(), String> {
    let first = units.first().ok_or(NO_UNIT)?;
    for (k, pair) in WORDS.windows(2).enumerate() {
        let ended = |unit: &&Unit| unit.parts[k].end_us;
        let begun = |unit: &&Unit| unit.parts[k + 1].begin_us;
        let late = units.iter().max_by_key(ended).unwrap_or(first);
        let early = units.iter().min_by_key(begun).unwrap_or(first);
        let (end_us, begin_us) = (ended(&late), begun(&early));
        if begin_us < end_us {
            return Err(format!(
                "the units were not in step: {} begins {} at {begin_us}, before {} ended {} at {end_us}",
                early.dir.display(),
                pair[1],
                late.dir.display(),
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
    let mut lines = Vec::with_capacity(2 * WORDS.len());
    for (k, phase) in WORDS.iter().enumerate() {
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
        .map_err(|_| "no memory for the merged file".to_owned())?;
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
    let mut phases = Vec::with_capacity(WORDS.len());
    for (k, phase) in WORDS.iter().enumerate() {
        let (mut rows, mut hit_bytes, mut fill_bytes) = (0u64, 0u64, 0u64);
        let mut each = Vec::with_capacity(units.len());
        for unit in units {
            let part = &unit.parts[k];
            let past = || format!("the sums of {phase} pass u64");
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

/// `Each` is one unit's entry under a phase of the run's `cell-record`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "a member the merge reads no value of is decoded for its JSON type alone"
)]
struct Each {
    begin_us: u64,
    end_us: u64,
    rows: u64,
    hit_bytes: u64,
    fill_bytes: u64,
}

/// `Phase` is one entry of `phases` in the run's `cell-record`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "the members the merge reads no value of are decoded for their JSON type alone"
)]
struct Phase {
    phase: String,
    begin_us: u64,
    #[serde(deserialize_with = "stated")]
    command_us: Option<u64>,
    end_us: u64,
    units: Vec<Keyed<Each>>,
    rows: u64,
    hit_bytes: u64,
    fill_bytes: u64,
}

/// `Member` is one entry of `units` in the run's `cell-record`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(
    dead_code,
    reason = "the members the merge reads no value of are decoded for their JSON type alone"
)]
struct Member {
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
}

/// `Merged` is the run's `cell-record` as [`record`] writes it: its seventeen keys, each of the JSON type the merge writes. The first eleven are the keys of [`COMPARED`].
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
    units: Vec<Keyed<Member>>,
    phases: Vec<Keyed<Phase>>,
    bound_ppm: u64,
    #[serde(deserialize_with = "stated")]
    samples_sha256: Option<String>,
    #[serde(deserialize_with = "stated")]
    refusal: Option<String>,
    exit: u64,
}

impl Merged {
    /// `written` holds the decoded values to the ones the merge writes together. Exit 0 stands beside a samples digest, no refusal, one unit or more and the five phases in order; exit 1 beside a refusal, no samples digest and either no phase or the five. The compared keys but `form` and `shape` are stated where a unit stands and null where none does, and a record of no unit states no shape and no phase.
    fn written(&self) -> bool {
        let phased = self.phases.len() == WORDS.len()
            && (self.phases.iter().zip(WORDS)).all(|(Keyed(phase), word)| phase.phase == word);
        let united = !self.units.is_empty();
        let ended = match (self.exit, &self.refusal, &self.samples_sha256) {
            (0, None, Some(digest)) => hex(digest, 64) && united && phased,
            (1, Some(_), None) => phased || self.phases.is_empty(),
            _ => false,
        };
        let compared = [
            self.run.is_some(),
            self.cycle.is_some(),
            self.kind.is_some(),
            self.class.is_some(),
            self.seed.is_some(),
            self.commit.is_some(),
            self.executable_sha256.is_some(),
            self.tools_sha256.is_some(),
            self.workload_sha256.is_some(),
        ];
        ended
            && (1..=1_000_000).contains(&self.bound_ppm)
            && compared.iter().all(|stated| *stated == united)
            && (united || (self.shape.is_none() && self.phases.is_empty()))
    }
}

pub(crate) fn record(
    given: &Given,
    units: &[Stated],
    phases: Value,
    (samples_sha256, refusal): (Option<String>, Option<String>),
) -> Value {
    let mut record = serde_json::Map::new();
    for key in COMPARED {
        let value = units
            .first()
            .map_or(Value::Null, |unit| unit.record[key].clone());
        record.insert(key.to_owned(), value);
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
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "merge: {why}\n{USAGE}").and_then(|()| err.flush());
    2
}

pub(crate) fn told(note: &str) {
    let mut err = io::stderr().lock();
    let _ = writeln!(err, "merge: {note}").and_then(|()| err.flush());
}

pub(crate) fn identity(dir: &Path) -> io::Result<(u64, u64)> {
    std::fs::metadata(dir).map(|meta| (meta.dev(), meta.ino()))
}

fn unmarked(state: &Path) -> Result<(), String> {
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
    let merged = canonical(Some(earlier), RECORD)
        .is_ok_and(|record| Merged::deserialize(&record).is_ok_and(|merged| merged.written()));
    match merged {
        true => Ok(()),
        false => Err(stated(format!(
            "its {RECORD} is no record of a merge, and the merge removes an earlier merge's files alone"
        ))),
    }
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
    unmarked(&given.state)
}

type Remove<'r> = dyn FnMut(&Path, &str) -> io::Result<()> + 'r;
type Publish<'p> = dyn FnMut(&Path, &str, &[u8]) -> io::Result<()> + 'p;

fn cleared(state: &Path, remove: &mut Remove<'_>) -> Result<(), String> {
    let names = [RECORD, SAMPLES].map(|name| [format!("{name}.tmp"), name.to_owned()]);
    for name in names.as_flattened() {
        match std::fs::symlink_metadata(state.join(name)) {
            Ok(meta) if meta.is_file() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(format!("{name}: no regular file")),
            Err(error) => return Err(format!("{name}: {:?}", error.kind())),
        }
    }
    for name in names.as_flattened() {
        remove(state, name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    }
    Ok(())
}

pub(crate) struct Effects<'e> {
    pub(crate) placed: &'e dyn Fn(&Path) -> io::Result<(u64, u64)>,
    pub(crate) lock: &'e mut dyn FnMut(&Path) -> io::Result<OwnerLock>,
    pub(crate) publish: &'e mut Publish<'e>,
    pub(crate) remove: &'e mut Remove<'e>,
    pub(crate) told: &'e mut dyn FnMut(&str),
}

struct Closing<'c, 'e> {
    given: &'c Given,
    publish: &'c mut Publish<'e>,
    remove: &'c mut Remove<'e>,
    written: Value,
    why: Vec<String>,
    left: Vec<String>,
    unstated: bool,
}

impl Closing<'_, '_> {
    fn discard(&mut self, name: &str) -> bool {
        match (self.remove)(&self.given.state, name) {
            Ok(()) => true,
            Err(error) => {
                let kind = error.kind();
                self.left
                    .push(format!("{name}: its removal failed: {kind:?}"));
                false
            }
        }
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
        (self.publish)(&self.given.state, RECORD, line.as_bytes())
    }

    fn stands(&self) -> bool {
        let line = format!("{}\n", self.written);
        let read = read_text(&self.given.state, RECORD);
        read.is_ok_and(|read| read.as_deref() == Some(line.as_bytes()))
    }

    fn retract(&mut self, failure: String) {
        self.why.push(failure);
        self.written["samples_sha256"] = Value::Null;
        self.written["exit"] = 1.into();
        self.written["refusal"] = self.refusal().into();
        let rewritten = self.put().is_ok();
        let retracted = rewritten || self.discard(RECORD) || self.stands();
        let kept = retracted && !self.discard(SAMPLES);
        self.written["refusal"] = self.refusal().into();
        if rewritten
            && kept
            && let Err(error) = self.put()
        {
            let kind = error.kind();
            self.left
                .push(format!("{RECORD}: its rewrite failed: {kind:?}"));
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
        placed,
        lock,
        publish,
        remove,
        told,
    } = effects;
    let given = match given(var) {
        Ok(given) => given,
        Err(why) => return usage(&why),
    };
    // SAFETY: The `geteuid` contract permits an unconditional call.
    let user = unsafe { libc::geteuid() };
    if let Err(why) = prepared(&given, user, placed) {
        return usage(&why);
    }
    let lock = match lock(&given.state) {
        Ok(lock) => lock,
        Err(error) => {
            return usage(&format!(
                "KESTRIKE_CELL_STATE: the owner lock: {:?}",
                error.kind()
            ));
        }
    };
    if let Err(why) = unmarked(&given.state).and_then(|()| cleared(&given.state, remove)) {
        return usage(&why);
    }
    let ruled = (given.units.iter().enumerate())
        .try_for_each(|(k, dir)| entry_rule(dir, user).map_err(named(k, dir)));
    let read = ruled.map_err(Unread::unstated);
    let (units, outcome) = match read.and_then(|()| read_units(&given, FILE_LIMIT)) {
        Ok((locks, stated, units)) => {
            let checked = loaded(&units).and_then(|()| in_step(&units));
            let outcome = checked.and_then(|()| Ok((merged(&units, FILE_LIMIT)?, summed(&units)?)));
            drop(locks);
            (stated, outcome)
        }
        Err(Unread { stated, why }) => (stated, Err(why)),
    };
    let mut closing = Closing {
        given: &given,
        publish,
        remove,
        written: Value::Null,
        why: Vec::new(),
        left: Vec::new(),
        unstated: false,
    };
    let (phases, samples_sha256) = match outcome {
        Ok((text, phases)) => match (closing.publish)(&given.state, SAMPLES, text.as_bytes()) {
            Ok(()) => (phases, Some(sha256_of(text.as_bytes()))),
            Err(error) => {
                closing.discard(SAMPLES);
                closing.why.push(format!("{SAMPLES}: {:?}", error.kind()));
                (phases, None)
            }
        },
        Err(why) => {
            closing.why.push(why);
            (Value::Array(Vec::new()), None)
        }
    };
    let refusal = (!closing.why.is_empty()).then(|| closing.refusal());
    closing.written = record(&given, &units, phases, (samples_sha256, refusal));
    let first = closing.put();
    if let Err(error) = first {
        closing.retract(format!("{RECORD}: {:?}", error.kind()));
    }
    let mut unprinted = None;
    if let Err(error) = tagged(out, "RECORD", &closing.written.to_string()) {
        let failure = format!("standard output: {:?}", error.kind());
        let refused = closing.written["exit"] == 1 && closing.stands();
        if !refused {
            closing.retract(failure.clone());
        }
        unprinted = Some(failure);
    }
    drop(lock);
    let notes = unprinted.iter().chain(&closing.left);
    notes.for_each(|note| told(note));
    i32::from(closing.written["exit"] != 0)
}

/// The merge of one run's units; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell's run: the state directories of its measure units and the KESTRIKE_CELL_* variables of the merge's usage text"]
fn merge() {
    if let Err(why) = super::tools::limits_as_errors() {
        std::process::exit(usage(&why));
    }
    std::process::exit(command(
        &|name| std::env::var_os(name),
        &mut io::stdout().lock(),
        Effects {
            placed: &identity,
            lock: &mut OwnerLock::acquire,
            publish: &mut state::publish,
            remove: &mut state::remove,
            told: &mut told,
        },
    ));
}
