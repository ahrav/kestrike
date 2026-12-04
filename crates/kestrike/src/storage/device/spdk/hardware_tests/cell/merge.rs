//! The ignored `merge` case combines the files of one run's units. Each unit corresponds to one `measure` command. Only a successful merge produces `cell-samples`, which contains the common header, one span per phase from the earliest `begin_us` to the latest `end_us`, and all units' rows in `KESTRIKE_CELL_UNITS` order. For each phase, `cell-record` reports `rows`, `hit_bytes` and acknowledged `fill_bytes` per unit and in total.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::binding::OwnerLock;
use super::inputs::Reader;
use super::measure::{settled, state_rule, tagged};
use super::owner::FORM;
use super::phases::WORDS;
use super::record::{IDENTITY, RECORD, SAMPLES};
use super::samples::{FILE_LIMIT, header_line};
use super::state;
use super::tape::Header;
use super::tools::sha256_of;

pub(crate) const USAGE: &str = "\
merge: the samples of N measure units of one run, merged into one samples file and one record of the run.
A unit is one measure command of the N, each on a device, a state directory and an owner CPU of its own and
stepped by its starter through KESTRIKE_CELL_STEP. Run the ignored case behind the units, as the user that owns
the run's directory:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::merge::merge --nocapture
Required variables:
  KESTRIKE_CELL_STATE          the run's directory, an absolute path: mode 0700, owned by the command's user,
                               outside /run, none of the units' directories by device and inode, and holding
                               no cell-identity, which every unit's directory holds; each missing level is
                               made with mode 0700
  KESTRIKE_CELL_UNITS          the units' state directories, 1 to 64 absolute paths joined by ':', each once
Optional:
  KESTRIKE_CELL_GENERATOR_PPM  the bound on each unit's generator share in parts per million, 1 to 1000000;
                               250000 where unset
The merge first removes every cell-record and cell-samples that stands in the run's directory, with the
staging file an interrupted merge left beside each, behind a check
that both are regular files or absent. The two files are published one behind the other: a merge that ends
between them leaves a cell-samples with no cell-record, which the next merge removes. It holds the owner lock of
the run's directory and of each unit whose
cell-record stands, and reads each unit's cell-record, cell-identity and cell-samples
once each, through one descriptor. A unit's samples file holds the header its record names and the five phases in
order, and the units' files and the merged file stand in memory together: at most about 16 GiB.
It refuses, naming the unit: a unit's directory that is no directory of mode 0700 owned by the command's user
or whose owner lock is held; a record, identity or samples file
that is missing, of another form or not the form the measure command writes; a record whose exit is not 0; a
samples file whose SHA-256 is not its record's samples_sha256, or that lacks its record's header or the five
phases in order, or holds a get under load or refill; a generator of null, or a share_ppm at or above the
bound; units that differ in form, run,
cycle, kind, class, seed, commit, executable_sha256, tools_sha256, workload_sha256 or the six members of shape; two
units of one
device (a serial or a namespace in common) or of one owner CPU (cpus.owner); hugepages set in one unit and not
another, shares that differ, or shares that sum past the most free pages a unit read; units not in step, where
one unit begins a phase before another unit ended the phase ahead of it; and a merged file that would pass
8 GiB.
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
Exit 0: the merged cell-samples and the run's cell-record are written and RECORD is printed. Exit 1: a refusal,
with the record's refusal and no samples file, or a write that failed. Exit 2: this text, for a variable, the
run's directory, its owner lock or the removal of an earlier file.";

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
        let end = rest.find('\n')?;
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

pub(crate) struct Unit {
    pub(crate) dir: PathBuf,
    pub(crate) record: Value,
    pub(crate) serial: String,
    pub(crate) namespace: String,
    pub(crate) owner: u64,
    pub(crate) hugepages: Option<(u64, u64)>,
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

fn read_json(dir: &Path, name: &str) -> Result<Value, String> {
    let read = state::read_bounded(dir, name, state::TEXT_LIMIT);
    let read = read.map_err(|error| format!("{name}: {:?}", error.kind()))?;
    if read
        .as_ref()
        .is_some_and(|bytes| bytes.len() > state::TEXT_LIMIT)
    {
        return Err(format!("{name} is longer than {} bytes", state::TEXT_LIMIT));
    }
    canonical(read, name)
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

struct Head {
    record: Value,
    identity: Value,
    header: String,
    file: File,
    len: u64,
}

fn head(dir: &Path, bound_ppm: u64) -> Result<Head, String> {
    let record = read_json(dir, RECORD)?;
    if record["exit"].as_u64() != Some(0) {
        return Err(format!("{RECORD} reads exit {}", record["exit"]));
    }
    let share = record["generator"]["share_ppm"].as_u64();
    let share = share.ok_or_else(|| format!("{RECORD} reads a generator of null"))?;
    if share >= bound_ppm {
        return Err(format!(
            "the generator's share of {share} ppm is at or above the bound of {bound_ppm}"
        ));
    }
    let keyed = (COMPARED
        .iter()
        .chain(&["cpus", "hugepages", "samples_sha256"]))
    .all(|key| record.get(key).is_some());
    let texts = ["run", "kind", "class", "commit", "workload_sha256"];
    let typed = texts.iter().all(|key| record[key].is_string())
        && ["seed", "cycle"].iter().all(|key| record[key].is_u64());
    if !(keyed && typed) {
        return Err(format!(
            "{RECORD} is not of the form the measure command writes"
        ));
    }
    let identity = read_json(dir, IDENTITY)?;
    if ["run", "cycle", "bytes"]
        .iter()
        .any(|key| identity.get(key).is_none())
    {
        return Err(format!(
            "{IDENTITY} is not of the form the measure command writes"
        ));
    }
    if ["run", "cycle"]
        .iter()
        .any(|key| identity[key] != record[key])
    {
        return Err(format!(
            "{IDENTITY} is of another run or cycle than {RECORD}"
        ));
    }
    let text = |key: &str| record[key].as_str().map(str::to_owned);
    let header = Header {
        kind: text("kind").unwrap_or_default(),
        seed: record["seed"].as_u64().unwrap_or(0),
        workload_sha256: text("workload_sha256").unwrap_or_default(),
    };
    let header = header_line(&header, &text("run").unwrap_or_default());
    let (file, len) = opened(dir)?;
    Ok(Head {
        record,
        identity,
        header,
        file,
        len,
    })
}

fn unit(dir: &Path, head: Head) -> Result<Unit, String> {
    let Head {
        record,
        identity,
        header,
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
        || Some(sha256_of(&bytes).as_str()) != record["samples_sha256"].as_str()
    {
        return Err(format!(
            "{SAMPLES} is not the file its record's samples_sha256 names"
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("{SAMPLES} is no UTF-8"))?;
    let parts = parts(&text, &header)?;
    let field = |value: &Value, key: &str| value[key].as_str().map(str::to_owned);
    let (serial, namespace) = (field(&identity, "serial"), field(&identity, "namespace"));
    let owner = record["cpus"]["owner"].as_u64();
    let (Some(serial), Some(namespace), Some(owner)) = (serial, namespace, owner) else {
        return Err(format!(
            "{IDENTITY} or {RECORD} names no device or owner CPU"
        ));
    };
    let pages = &record["hugepages"];
    let hugepages = match (
        pages.is_null(),
        pages["share"].as_u64(),
        pages["free"].as_u64(),
    ) {
        (true, ..) => None,
        (false, Some(share), Some(free)) => Some((share, free)),
        (false, ..) => return Err(format!("{RECORD} holds hugepages of another form")),
    };
    Ok(Unit {
        dir: dir.to_owned(),
        record,
        serial,
        namespace,
        owner,
        hugepages,
        parts,
        text,
    })
}

fn named(k: usize, dir: &Path) -> impl Fn(String) -> String + '_ {
    move |why| format!("unit {} {}: {why}", k + 1, dir.display())
}

fn passes(limit: u64) -> String {
    format!("the merged file would pass {limit} bytes")
}

pub(crate) fn read_units(given: &Given, limit: u64) -> Result<(Vec<OwnerLock>, Vec<Unit>), String> {
    if given.units.is_empty() {
        return Err("KESTRIKE_CELL_UNITS names no unit".to_owned());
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
        heads.push(head(dir, given.bound_ppm).map_err(named(k, dir))?);
    }
    let lines = WORDS.len() as u64 * PHASE_LINES_MAX;
    let rows = |head: &Head| {
        head.len
            .saturating_sub(head.header.len() as u64 + 1 + lines)
    };
    if heads.iter().map(rows).fold(0, u64::saturating_add) > limit {
        return Err(passes(limit));
    }
    let units = (given.units.iter().zip(heads).enumerate())
        .map(|(k, (dir, head))| unit(dir, head).map_err(named(k, dir)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((locks, units))
}

fn membered(shape: &Value) -> Value {
    let mut members = shape.clone();
    if let Some(members) = members.as_object_mut() {
        members.remove("sha256");
    }
    members
}

pub(crate) fn apart(units: &[Unit]) -> Result<(), String> {
    let first = &units[0];
    let differs = |unit: &Unit, key: &str| match key {
        "shape" => membered(&unit.record[key]) != membered(&first.record[key]),
        _ => unit.record[key] != first.record[key],
    };
    for (k, unit) in units.iter().enumerate().skip(1) {
        if let Some(key) = COMPARED.iter().find(|&&key| differs(unit, key)) {
            return Err(named(k, &unit.dir)(format!("differs from unit 1 in {key}")));
        }
    }
    for (k, unit) in units.iter().enumerate() {
        for (j, other) in units.iter().enumerate().take(k) {
            let (j, k) = (j + 1, k + 1);
            if unit.serial == other.serial || unit.namespace == other.namespace {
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

pub(crate) fn in_step(units: &[Unit]) -> Result<(), String> {
    for (k, pair) in WORDS.windows(2).enumerate() {
        let ended = |unit: &&Unit| unit.parts[k].end_us;
        let begun = |unit: &&Unit| unit.parts[k + 1].begin_us;
        let late = units.iter().max_by_key(ended).unwrap_or(&units[0]);
        let early = units.iter().min_by_key(begun).unwrap_or(&units[0]);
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

fn span(units: &[Unit], k: usize) -> (u64, Option<u64>, u64) {
    let parts = || units.iter().map(|unit| &unit.parts[k]);
    let first = &units[0].parts[k];
    let begin_us = parts().map(|part| part.begin_us).min();
    let command_us = parts().filter_map(|part| part.command_us).min();
    let end_us = parts().map(|part| part.end_us).max();
    (
        begin_us.unwrap_or(first.begin_us),
        command_us,
        end_us.unwrap_or(first.end_us),
    )
}

pub(crate) fn merged(units: &[Unit], limit: u64) -> Result<String, String> {
    let text = &units[0].text;
    let header = &text[..text.find('\n').map_or(0, |end| end + 1)];
    let mut lines = Vec::with_capacity(2 * WORDS.len());
    for (k, phase) in WORDS.iter().enumerate() {
        let (begin_us, command_us, end_us) = span(units, k);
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
        let (begin_us, command_us, end_us) = span(units, k);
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
    units: &[Unit],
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

pub(crate) fn identity(dir: &Path) -> io::Result<(u64, u64)> {
    std::fs::metadata(dir).map(|meta| (meta.dev(), meta.ino()))
}

pub(crate) fn prepared(
    given: &Given,
    user: u32,
    placed: &dyn Fn(&Path) -> io::Result<(u64, u64)>,
) -> Result<(), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    settled(&given.state, user)?;
    state_rule(&given.state, user).map_err(stated)?;
    let run = placed(&given.state).map_err(|error| stated(format!("{:?}", error.kind())))?;
    let unit = |dir: &PathBuf| placed(dir).is_ok_and(|dir| dir == run);
    if given.units.iter().any(unit) {
        return Err(stated("the directory of a unit".to_owned()));
    }
    match std::fs::symlink_metadata(given.state.join(IDENTITY)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(stated(format!("{IDENTITY}: {:?}", error.kind()))),
        Ok(_) => Err(stated(format!(
            "the directory of a measure unit, which holds {IDENTITY}"
        ))),
    }
}

fn cleared(state: &Path) -> Result<(), String> {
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
        state::remove(state, name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    }
    Ok(())
}

pub(crate) fn command(
    var: &dyn Fn(&str) -> Option<OsString>,
    out: &mut impl Write,
    publish: &mut dyn FnMut(&Path, &str, &[u8]) -> io::Result<()>,
) -> i32 {
    let given = match given(var) {
        Ok(given) => given,
        Err(why) => return usage(&why),
    };
    // SAFETY: The `geteuid` contract permits an unconditional call.
    let user = unsafe { libc::geteuid() };
    if let Err(why) = prepared(&given, user, &identity) {
        return usage(&why);
    }
    let lock = match OwnerLock::acquire(&given.state) {
        Ok(lock) => lock,
        Err(error) => {
            return usage(&format!(
                "KESTRIKE_CELL_STATE: the owner lock: {:?}",
                error.kind()
            ));
        }
    };
    if let Err(why) = cleared(&given.state) {
        return usage(&why);
    }
    let ruled = (given.units.iter().enumerate())
        .try_for_each(|(k, dir)| state_rule(dir, user).map_err(named(k, dir)));
    let (units, outcome) = match ruled.and_then(|()| read_units(&given, FILE_LIMIT)) {
        Ok((locks, units)) => {
            let checked = apart(&units).and_then(|()| in_step(&units));
            let outcome = checked.and_then(|()| Ok((merged(&units, FILE_LIMIT)?, summed(&units)?)));
            drop(locks);
            (units, outcome)
        }
        Err(why) => (Vec::new(), Err(why)),
    };
    let (phases, ended) = match outcome {
        Ok((text, phases)) => {
            let published = publish(&given.state, SAMPLES, text.as_bytes());
            let ended = match published {
                Ok(()) => (Some(sha256_of(text.as_bytes())), None),
                Err(error) => {
                    let _ = state::remove(&given.state, SAMPLES);
                    (None, Some(format!("{SAMPLES}: {:?}", error.kind())))
                }
            };
            (phases, ended)
        }
        Err(why) => (Value::Array(Vec::new()), (None, Some(why))),
    };
    let mut written = record(&given, &units, phases, ended);
    let line = format!("{written}\n");
    if let Err(error) = publish(&given.state, RECORD, line.as_bytes()) {
        let _ = state::remove(&given.state, SAMPLES);
        written["samples_sha256"] = Value::Null;
        written["refusal"] = format!("{RECORD}: {:?}", error.kind()).into();
        written["exit"] = 1.into();
        let line = format!("{written}\n");
        if publish(&given.state, RECORD, line.as_bytes()).is_err() {
            let _ = state::remove(&given.state, RECORD);
        }
    }
    drop(lock);
    let exit = i32::from(written["exit"] != 0);
    match tagged(out, "RECORD", &written.to_string()) {
        Ok(()) => exit,
        Err(_) => 1,
    }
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
        &mut state::publish,
    ));
}
