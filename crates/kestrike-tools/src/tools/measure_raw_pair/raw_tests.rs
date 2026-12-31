//! The fixture raw samples files of a small workload, made from its tape by this file's own reader, and the
//! cases of the reader: it takes the fixture files and refuses each file that differs from the tape, the
//! workload or the form in one place.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use super::{
    COMMAND_MAX_BYTES, COMMANDS_MAX, Counters, DATA_BYTES, Flight, Grounded, HeldRead,
    LINE_MAX_BYTES, LOST_US, Look, NAMED, Opened, PAGE_BINS, PAGE_BOUND_US, Page, Pages, Part,
    QUEUE, QUEUE_PER_OBJECT, ROWS_PER_SECOND, Raw, Refused, SLOTS, SPAN_GIB_MAX, SPAN_MAX_US,
    STATELESS, STRIPE_DATAGRAMS, Sample, UNIT_BYTES, Which, queue, storage,
};
use super::{COUNTER_NAMES, COUNTERS, Snapshot, bounded};
use crate::heap::{asked, limited};
use crate::measure::bounds::COUNT_MAX;
use crate::measure::reader::{Value, parse};
use crate::measure::sha256;
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::rust_text::{code, code_text};
use crate::tools::measure_raw_pair::command::PENDING;
use crate::tools::measure_raw_pair::plan::NAMES;
use crate::tools::measure_raw_pair::plan::tests::SMALL;
use crate::tools::measure_raw_pair::schedule::Schedule;

/// A workload of the kind's four classes whose open section holds 3,000 rows for its steady span: under seed 3,
/// 2,211 reads (472, 577, 690 and 472 by class) and 789 writes, so each p99 row counts 368 rows or more.
pub(crate) const WORKLOAD: &str = r#"{"kind":"io2","inputs":[],"sizes":{"object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"volume_gib":1,"population_objects":64,"keys":"uniform"},"rates":{"concurrency":4,"requests_per_second":500,"miss_share":0.25,"raw_flush":false},"durations":{"steady_s":6,"saturation_s":1,"restart_span_s":2,"refill_cap_s":1},"seeds":[3,5]}"#;
pub(crate) const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The patch set of the fixture headers: a file states one digest as its install's and as its commit's.
pub(crate) const PATCHES: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
/// The two patch sets as a fixture header's `facts` hold them, ahead of the plan's digest.
pub(crate) const PATCHED: &str = r#""install_patches":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08","commit_patches":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08""#;
pub(crate) const BEGIN_US: u64 = 1000;

/// The refusal of a header of `which` whose `facts` are not its form's members in their order, where the
/// header states the fixture's two patch sets.
fn other_facts(which: Which) -> String {
    let form = match which {
        Which::Volume => "the volume's three, those of its arm",
        Which::Wire => "the wire's datagram counts",
    };
    format!(
        "holds other facts than {form}, install_patches, commit_patches and the digests of its plan and its tape; it states install_patches \"{PATCHES}\" and commit_patches \"{PATCHES}\""
    )
}

pub(crate) fn workload() -> Workload {
    workload_for(1)
}

/// The fixture workload with its rate parts' span set to `saturation_s` seconds.
pub(crate) fn workload_for(saturation_s: u64) -> Workload {
    workload_at(4, saturation_s)
}

/// The fixture workload with its rate parts' depth set to `concurrency` and their span to `saturation_s`
/// seconds.
pub(crate) fn workload_at(concurrency: u64, saturation_s: u64) -> Workload {
    let text = WORKLOAD
        .replace(
            "\"concurrency\":4",
            &format!("\"concurrency\":{concurrency}"),
        )
        .replace(
            "\"saturation_s\":1",
            &format!("\"saturation_s\":{saturation_s}"),
        );
    Workload::read(text.as_bytes()).expect("the fixture workload reads")
}

/// The fixture workload's text with `rate` requests a second for a steady span of `steady_s` seconds.
pub(crate) fn paced(rate: u64, steady_s: u64) -> String {
    WORKLOAD
        .replace(
            "\"requests_per_second\":500",
            &format!("\"requests_per_second\":{rate}"),
        )
        .replace("\"steady_s\":6", &format!("\"steady_s\":{steady_s}"))
}

/// The plan file of the fixture workload at `concurrency` and `saturation_s`, as a raw case reads it: the text
/// of this file's own, apart from the tool's printer.
pub(crate) fn plan_text(concurrency: u64, saturation_s: u64) -> String {
    format!(
        "object_bytes 8192 15743 241011 8076\nmetadata_bytes 48 48 48 0\npopulation_objects 64\nvolume_gib 1\nconcurrency {concurrency}\nsteady_s 6\nsaturation_s {saturation_s}\nraw_flush false\n"
    )
}

/// The SHA-256 of the tape the tape writer prints for `workload` and `seed`, which a raw case states of the tape
/// file it read.
pub(crate) fn tape_sha256(workload: &Workload, seed: u64) -> String {
    let mut bytes = Vec::new();
    tape::write(workload, seed, &mut bytes).expect("the tape is written");
    sha256::hex(&bytes)
}

/// A row as an accepted file holds it, for the cases of the modules that read an accepted file: one that
/// started at its intended send, so its span is its latency.
pub(crate) fn sample(end_us: u64, latency_us: u64, class: u8, above: bool, ok: bool) -> Sample {
    started(end_us - latency_us, end_us, latency_us, (class, above, ok))
}

/// A row as an accepted file holds it that started at `start_us`, at or behind its intended send, and ended at
/// `end_us`, `latency_us` behind that send.
pub(crate) fn started(
    start_us: u64,
    end_us: u64,
    latency_us: u64,
    (class, above, ok): (u8, bool, bool),
) -> Sample {
    Sample {
        end_us,
        latency_us,
        span_us: u32::try_from(end_us - start_us)
            .expect("a row lasts no longer than a stamp holds"),
        class,
        above,
        ok,
    }
}

/// A part as an accepted file holds it, for the cases of the modules that read an accepted file: one whose rows
/// started at their intended sends.
pub(crate) fn part(
    name: &'static str,
    depth: u64,
    (begin_us, end_us): (u64, u64),
    samples: Vec<Sample>,
) -> Part {
    Part {
        name,
        depth,
        begin_us,
        end_us,
        samples,
        lag_us: 0,
        counters: None,
        pages: None,
    }
}

/// [`part`] as a rate part of the wire's file holds it: with the snapshots of both ports' counters `ahead` of
/// it and `behind` it.
pub(crate) fn counted(part: Part, [ahead, behind]: [Snapshot; 2]) -> Part {
    Part {
        counters: Some([ahead, behind]),
        ..part
    }
}

/// What a line of a rate part of the fixture file of `which` holds behind its stamp: on the wire both ports'
/// counters, which stand still through the fixture's parts, and nothing on the volume.
pub(crate) fn bound(which: Which) -> &'static str {
    match which {
        Which::Volume => "",
        Which::Wire => r#","counters":{"client":[0,0,0,0,0],"owner":[0,0,0,0,0]}"#,
    }
}

/// The closing line of the rate part `name` of the fixture file of `which`, which ends at `end_us`.
fn closing_line(which: Which, name: &str, end_us: u64) -> String {
    let bound = bound(which);
    format!("{{\"part\":\"{name}\",\"end_us\":{end_us}{bound}}}\n")
}

/// A part's line of a fixture file as its text up to the colon ahead of its stamp, its stamp, and what stands
/// behind the stamp: the closing brace, behind the counters on a line of a rate part of the wire's.
pub(crate) fn stamped(line: &str) -> (&str, u64, &str) {
    let behind = line.find(",\"counters\"").unwrap_or(line.len() - 1);
    let (stamps, behind) = line.split_at(behind);
    let (held, stamp) = stamps.rsplit_once(':').expect("a part's line");
    let stamp = stamp.parse().expect("a part's stamp is a number");
    (held, stamp, behind)
}

/// The tape's rows as this file reads them from the tape's text: the open section's `(offset, above, class)` for
/// the steady span, and the classes of the load and the saturation sections.
pub(crate) struct Taped {
    pub(crate) open: Vec<(u64, bool, usize)>,
    pub(crate) load: Vec<usize>,
    pub(crate) saturation: Vec<usize>,
}

pub(crate) fn taped(seed: u64) -> Taped {
    taped_for(seed, 1)
}

pub(crate) fn taped_for(seed: u64, saturation_s: u64) -> Taped {
    taped_of(&workload_for(saturation_s), seed).0
}

/// The tape of `workload` and `seed`, printed once: its rows as this file reads them from its text, and the
/// SHA-256 of that text, which a raw case states of the tape file it read.
fn taped_of(workload: &Workload, seed: u64) -> (Taped, String) {
    let mut bytes = Vec::new();
    tape::write(workload, seed, &mut bytes).expect("the fixture tape is written");
    let mut taped = Taped {
        open: Vec::new(),
        load: Vec::new(),
        saturation: Vec::new(),
    };
    let mut section = String::new();
    for line in bytes.split(|byte| *byte == b'\n').skip(1) {
        match parse(line) {
            Ok(Value::Object(members)) => {
                let Some((_, Value::Text(name))) = members.first() else {
                    panic!("a section line names its section first");
                };
                section = name.clone();
            }
            Ok(Value::Array(row)) => {
                let (Value::Integer(key), Value::Integer(class)) = (&row[2], &row[3]) else {
                    panic!("a tape row holds its key and class as integers");
                };
                let class = *class as usize;
                match (section.as_str(), &row[0]) {
                    ("load", _) => taped.load.push(class),
                    ("saturation", _) => taped.saturation.push(class),
                    (_, Value::Integer(offset)) if *offset < workload.steady_s() * 1_000_000 => {
                        let above = *key >= workload.population_objects();
                        taped.open.push((*offset, above, class));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (taped, sha256::hex(&bytes))
}

/// The words of a file of `which` as the two raw cases write them: its five parts in the file's order, and its
/// two operations, the read or the hit ahead of the write or the fill. The
/// fixtures and the expected refusals take them from here, apart from the reader's own tables.
pub(crate) fn words(which: Which) -> ([&'static str; 5], [&'static str; 2]) {
    match which {
        Which::Volume => (
            ["open", "read-1", "read", "write-1", "write"],
            ["read", "write"],
        ),
        Which::Wire => (["open", "hit-1", "hit", "fill-1", "fill"], ["hit", "fill"]),
    }
}

/// The index `j` of the open part's `k`th row of its operation and class, of `n` such rows: the rows of one
/// operation and class hold each `j` below `n` once, in an order that is not ascending.
fn spread(k: usize, n: usize) -> u64 {
    (k * 7 % n) as u64
}

/// The fixture file of `which` for `seed`. In the open part the volume's reads of class `c` last
/// `1000 + 1000 * c + j` microseconds from their intended send and its writes `9000 + j`; the wire's hits last
/// `100 + 2000 * c + 2 * j` and its fills `5000 + 2 * j`, `j` counting the rows of the operation and class from
/// 0. The two files differ in their steps, so a sum of one file's quantile and the other's median tells which
/// file gave which. Each rate part holds its rows over exactly one second: 250 at depth 1; at depth 4 the
/// volume holds 1,000 reads and 400 writes, the wire 500 hits and 800 fills. The wire's rows stand at equal
/// gaps, each in flight for half its gap. The volume's start in batches of the part's depth, as the raw volume
/// case starts them: a batch starts where its first row stands at equal gaps and is in flight for half of its
/// rows' gaps, so at depth 4 the 250 batches of reads start 4,000 microseconds apart and last 2,000, and the
/// 100 batches of writes start 10,000 apart and last 5,000.
pub(crate) fn samples(which: Which, seed: u64) -> String {
    samples_for(which, seed, 1)
}

/// [`samples`] for the workload whose rate parts span `saturation_s` seconds: each rate part holds the same
/// rows over exactly that span.
pub(crate) fn samples_for(which: Which, seed: u64, saturation_s: u64) -> String {
    samples_at(which, seed, (4, saturation_s))
}

/// [`samples_for`] for the workload whose rate parts have the depth `concurrency`: the parts hold the same
/// rows under that depth. No two of the wire's are in flight together. The volume's start in batches of the
/// depth, and the last batch of a part whose rows the depth does not divide holds the rows left.
pub(crate) fn samples_at(
    which: Which,
    seed: u64,
    (concurrency, saturation_s): (u64, u64),
) -> String {
    let workload = workload_at(concurrency, saturation_s);
    let (taped, taped_by) = taped_of(&workload, seed);
    let half = match which {
        Which::Volume => "volume",
        Which::Wire => "wire",
    };
    let (names, [below, above]) = words(which);
    let facts = match which {
        Which::Volume => r#""sector_bytes":512,"transfer_bytes":262144,"large_commands":1"#,
        Which::Wire => r#""data_datagrams":[2,2,30,1]"#,
    };
    let planned = sha256::hex(plan_text(concurrency, saturation_s).as_bytes());
    let mut text = format!(
        "{{\"raw\":\"{half}\",\"kind\":\"io2\",\"seed\":{seed},\"workload_sha256\":\"{}\",\"built_from\":\"{COMMIT}\",\"facts\":{{{facts},{PATCHED},\"plan_sha256\":\"{planned}\",\"tape_sha256\":\"{taped_by}\"}}}}\n",
        workload.sha256()
    );
    let slot_of = |above: bool, class: usize| if above { 4 } else { class };
    let mut counts = [0usize; 5];
    for (_, is_above, class) in &taped.open {
        counts[slot_of(*is_above, *class)] += 1;
    }
    let (read_base, write_base, class_step, step) = match which {
        Which::Volume => (1000, 9000, 1000, 1),
        Which::Wire => (100, 5000, 2000, 2),
    };
    text.push_str(&format!(
        "{{\"part\":\"open\",\"depth\":0,\"begin_us\":{BEGIN_US}}}\n"
    ));
    let mut seen = [0usize; 5];
    for (offset, is_above, class) in &taped.open {
        let slot = slot_of(*is_above, *class);
        let j = spread(seen[slot], counts[slot]);
        let latency = match is_above {
            true => write_base + step * j,
            false => read_base + class_step * *class as u64 + step * j,
        };
        seen[slot] += 1;
        let intended = BEGIN_US + offset;
        let op = if *is_above { above } else { below };
        text.push_str(&format!(
            "[{intended},{},{},\"{op}\",{class},\"ok\"]\n",
            intended + 2,
            intended + latency
        ));
    }
    let mut end_us = BEGIN_US + 6_020_000;
    text.push_str(&format!("{{\"part\":\"open\",\"end_us\":{end_us}}}\n"));
    let rows = match which {
        Which::Volume => [250, 1000, 250, 400],
        Which::Wire => [250, 500, 250, 800],
    };
    for (index, name) in names.into_iter().enumerate().skip(1) {
        let (depth, section) = match index {
            1 => (1, &taped.saturation),
            2 => (concurrency, &taped.saturation),
            3 => (1, &taped.load),
            _ => (concurrency, &taped.load),
        };
        let (begin_us, op) = (end_us + 10, if index < 3 { below } else { above });
        let gap = saturation_s * 1_000_000 / rows[index - 1];
        // The rows that start together: the part's depth on the volume, and one on the wire.
        let batch = match which {
            Which::Volume => depth,
            Which::Wire => 1,
        };
        let bound = bound(which);
        text.push_str(&format!(
            "{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":{begin_us}{bound}}}\n"
        ));
        for k in 0..rows[index - 1] {
            // The batch's first row and its count of rows: the depth's, or the rows left.
            let first = k / batch * batch;
            let together = batch.min(rows[index - 1] - first);
            let (start, class) = (begin_us + first * gap, section[k as usize % section.len()]);
            text.push_str(&format!(
                "[{start},{start},{},\"{op}\",{class},\"ok\"]\n",
                start + together * gap / 2
            ));
        }
        end_us = begin_us + saturation_s * 1_000_000;
        text.push_str(&closing_line(which, name, end_us));
    }
    text
}

/// Where the part `name` of the depth `depth` stands in the fixture file `text`: the places of its opening line
/// and of its closing line among the file's lines, counted from 0, and its begin.
pub(crate) fn part_of(text: &str, name: &str, depth: u64) -> (usize, usize, u64) {
    let opening = format!("{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":");
    let closing = format!("{{\"part\":\"{name}\",\"end_us\":");
    let place = |head: &str| text.lines().position(|line| line.starts_with(head));
    let at = place(&opening).expect("the part's opening line");
    let closed = place(&closing).expect("the part's closing line");
    let begin = stamped(text.lines().nth(at).expect("the part's opening line")).1;
    (at, closed, begin)
}

/// The volume's fixture file of seed 3 with the rows of its part `name`, a part at depth 4, one behind
/// another, as a wire's part holds them: row `k` starts `k` gaps behind the part's begin and ends half a gap
/// behind its start, the gap being the part's second over its rows. No two of the rows are in flight
/// together: the trace of a run that kept one row in flight, whatever depth the part states.
pub(crate) fn serial(name: &str) -> String {
    let text = samples(Which::Volume, 3);
    let (at, closed, begin_us) = part_of(&text, name, 4);
    let gap = 1_000_000 / (closed - at - 1) as u64;
    let relaid = |(index, line): (usize, &str)| match index.checked_sub(at + 1) {
        Some(k) if index < closed => {
            let start = begin_us + k as u64 * gap;
            with_stamps(line, [start, start, start + gap / 2]).expect("a row") + "\n"
        }
        _ => format!("{line}\n"),
    };
    text.lines().enumerate().map(relaid).collect()
}

/// The volume's fixture file of seed 3 with `extra` rows more in its last part, each started a microsecond
/// ahead of the end of the part's second and ended `lasting_us` behind its start, and the part closed at
/// `end_us`: a part that drains behind its span.
pub(crate) fn drained(extra: usize, lasting_us: u64, end_us: u64) -> String {
    drained_of(Which::Volume, extra, lasting_us, end_us)
}

/// [`drained`] for the file of `which`, whose last part holds 400 rows on the volume and 800 on the wire.
pub(crate) fn drained_of(which: Which, extra: usize, lasting_us: u64, end_us: u64) -> String {
    drained_for(which, 1, extra, lasting_us, end_us)
}

/// [`drained_of`] for the fixture file whose rate parts span `saturation_s` seconds: each further row starts
/// a microsecond ahead of the end of the last part's span.
fn drained_for(
    which: Which,
    saturation_s: u64,
    extra: usize,
    lasting_us: u64,
    end_us: u64,
) -> String {
    let text = samples_for(which, 3, saturation_s);
    let (name, op, rows) = match which {
        Which::Volume => ("write", "write", 400),
        Which::Wire => ("fill", "fill", 800),
    };
    // The open part closes at 6,021,000, and each of the four rate parts begins 10 microseconds behind the
    // part before it and closes at its span's end: at 10,021,040 for a span of one second.
    let span_end_us = BEGIN_US + 6_020_000 + 4 * (10 + saturation_s * 1_000_000);
    let closing = closing_line(which, name, span_end_us);
    let mut text = text
        .strip_suffix(closing.as_str())
        .expect("the last part's closing line")
        .to_owned();
    let load = taped_for(3, saturation_s).load;
    let started = span_end_us - 1;
    for k in 0..extra {
        let class = load[(rows + k) % load.len()];
        let ended = started + lasting_us;
        text.push_str(&format!(
            "[{started},{started},{ended},\"{op}\",{class},\"ok\"]\n"
        ));
    }
    text.push_str(&closing_line(which, name, end_us));
    text
}

pub(crate) fn read(which: Which, text: &str) -> Result<Raw, Refused> {
    read_for(which, text, &workload())
}

/// Reads `text` as a file of `which` for `workload`.
pub(crate) fn read_for(which: Which, text: &str, workload: &Workload) -> Result<Raw, Refused> {
    read_from(which, text.as_bytes(), workload)
}

/// Reads `source` as a file of `which` for `workload`, against the tape of its header's seed.
fn read_from(which: Which, source: impl BufRead, workload: &Workload) -> Result<Raw, Refused> {
    let opened = Opened::open(which, source, workload)?;
    let schedule = Schedule::of(workload, opened.seed())
        .expect("a header's seed is the workload's, and the workload's open part fits a part");
    opened.read(&schedule)
}

/// Reads `text` as a volume's file that the call names as the first unit's form.
pub(crate) fn read_named(text: &str) -> Result<Raw, Refused> {
    let workload = workload();
    let opened = Opened::open(Which::Volume, text.as_bytes(), &workload)?.named_first_unit();
    let schedule = Schedule::of(&workload, opened.seed())
        .expect("a header's seed is the workload's, and the workload's open part fits a part");
    opened.read(&schedule)
}

/// `text` with its line `at`, counted from 1, replaced by `with(line)`; `None` drops the line.
fn changed(text: &str, at: usize, with: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        match index + 1 == at {
            true => out.extend(with(line).map(|line| line + "\n")),
            false => out.push_str(&format!("{line}\n")),
        }
    }
    out
}

/// The row `line` with its member `at` replaced by `value`.
fn with_member(line: &str, at: usize, value: &str) -> Option<String> {
    let inner = line
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let mut fields: Vec<&str> = inner.expect("a row").split(',').collect();
    fields[at] = value;
    Some(format!("[{}]", fields.join(",")))
}

fn refusal(which: Which, text: &str) -> (usize, String) {
    let refused = read(which, text).expect_err("the file is refused");
    (refused.line, refused.reason)
}

/// The line `at` of `text`, counted from 1.
fn line(text: &str, at: usize) -> &str {
    text.lines().nth(at - 1).expect("the file holds the line")
}

/// The three stamps of the row `line`.
fn stamps(line: &str) -> [u64; 3] {
    let mut fields = line.strip_prefix('[').expect("a row").split(',');
    [(); 3].map(|()| {
        let field = fields.next().expect("a row holds three stamps");
        field.parse().expect("a stamp is a number")
    })
}

/// The row `line` with its three stamps replaced by `stamps`.
fn with_stamps(line: &str, [intended, start, end]: [u64; 3]) -> Option<String> {
    let inner = line
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let fields: Vec<&str> = inner.expect("a row").split(',').collect();
    let rest = fields[3..].join(",");
    Some(format!("[{intended},{start},{end},{rest}]"))
}

/// `text` with the row at its line `at` ended at `end_us`.
fn ended(text: &str, at: usize, end_us: u64) -> String {
    changed(text, at, |line| with_member(line, 2, &end_us.to_string()))
}

/// `text` with `by` added to every stamp from its line `from` on: a row's three stamps, and the begin or the end
/// of a part's line.
fn shifted(text: &str, from: usize, by: u64) -> String {
    let mut out = String::new();
    for (index, line) in text.lines().enumerate() {
        let moved = match (index + 1 >= from, line.starts_with('[')) {
            (false, _) => line.to_owned(),
            (true, true) => with_stamps(line, stamps(line).map(|stamp| stamp + by)).expect("a row"),
            (true, false) => {
                let (held, stamp, behind) = stamped(line);
                format!("{held}:{}{behind}", stamp + by)
            }
        };
        out.push_str(&format!("{moved}\n"));
    }
    out
}

/// The fixture file of `which` with its last open row, at line 3,002, started `wait_us` behind its intended send
/// and ended `span_us` behind its start, and every line behind that row moved 2^33 microseconds on, so the open
/// part closes behind the row.
fn delayed(which: Which, wait_us: u64, span_us: u64) -> String {
    let text = shifted(&samples(which, 3), 3003, 1 << 33);
    changed(&text, 3002, |line| {
        let start = stamps(line)[0] + wait_us;
        with_stamps(line, [stamps(line)[0], start, start + span_us])
    })
}

/// The fixture file of `which` and seed 3 for the workload at `concurrency`, with its first `rows` open rows,
/// from line 3, held in flight, and each open row behind them but the last ended at the next row's start. On
/// the volume the held rows end at the open part's end. On the wire they are a burst: they start together,
/// at the start of the last of them, and each ends 999,999 microseconds behind that start, inside the second
/// behind which the raw wire case ends an exchange as lost, so each is `ok`, a trace a pinger can write. The
/// held rows are in flight at the start of each row behind them, on the wire of each that starts inside
/// that second, and of the rows behind them none is in flight at the start of the next.
pub(crate) fn held_open(which: Which, concurrency: u64, rows: usize) -> String {
    let text = samples_at(which, 3, (concurrency, 1));
    // Each line's start where it is a row, for the burst and for the row ahead of it.
    let starts: Vec<u64> = text
        .lines()
        .map(|row| match row.starts_with('[') {
            true => stamps(row)[1],
            false => 0,
        })
        .collect();
    // The start and the end of a held row that the fixture starts at `started`.
    let held = |started: u64| match which {
        Which::Volume => (started, BEGIN_US + 6_020_000),
        Which::Wire => (starts[rows + 1], starts[rows + 1] + LOST_US - 1),
    };
    let rewritten = |(index, row): (usize, &str)| {
        let at = index + 1;
        if (3..3 + rows).contains(&at) {
            let [intended, started, _] = stamps(row);
            let (started, ended) = held(started);
            with_stamps(row, [intended, started, ended]).expect("a row") + "\n"
        } else if (3 + rows..3002).contains(&at) {
            let [intended, started, _] = stamps(row);
            with_stamps(row, [intended, started, starts[index + 1]]).expect("a row") + "\n"
        } else {
            format!("{row}\n")
        }
    };
    text.lines().enumerate().map(rewritten).collect()
}

/// The reader takes both fixture files of either seed: five parts at the depths 0, 1, 4, 1 and 4, the open part
/// with the tape's 3,000 rows, each row's latency counted from its intended send. A part and a row that the
/// cases of another module build read back as they were built.
#[test]
fn the_reader_takes_the_fixture_files_of_the_tape() {
    let row = sample(15, 5, 2, true, false);
    let built = part("write", 4, (10, 20), vec![row]);
    assert_eq!(
        (
            built.name(),
            built.depth(),
            built.begin_us(),
            built.end_us()
        ),
        ("write", 4, 10, 20)
    );
    assert_eq!(built.samples(), [row]);
    assert_eq!(
        (row.end_us(), row.latency_us(), row.class()),
        (15, 5, 2),
        "a row that ended at 15, intended at 10"
    );
    assert!(row.above() && !row.ok());
    for (which, rows) in [
        (Which::Volume, [3000, 250, 1000, 250, 400]),
        (Which::Wire, [3000, 250, 500, 250, 800]),
    ] {
        let text = samples(which, 3);
        let raw = read(which, &text).unwrap();
        assert_eq!(raw.which, which);
        assert_eq!(raw.header, line(&text, 1));
        let held: Vec<_> = raw
            .parts
            .iter()
            .map(|part| (part.depth, part.samples.len()))
            .collect();
        assert_eq!(
            held,
            [0, 1, 4, 1, 4].into_iter().zip(rows).collect::<Vec<_>>()
        );
        assert_eq!(
            (raw.parts[0].begin_us, raw.parts[0].end_us),
            (BEGIN_US, BEGIN_US + 6_020_000)
        );
        let open = &raw.parts[0].samples;
        let (reads, writes) = (
            open.iter().filter(|row| !row.above).count(),
            open.iter().filter(|row| row.above).count(),
        );
        assert_eq!((reads, writes), (2211, 789));
        assert!(open.iter().all(|row| row.ok));
        let first = taped(3).open[0];
        assert_eq!(
            first,
            (0, false, 1),
            "a read of class 1 at the part's begin"
        );
        let latency = if which == Which::Volume { 2000 } else { 2100 };
        let expected = Sample {
            end_us: BEGIN_US + latency,
            latency_us: latency,
            span_us: latency as u32 - 2,
            class: 1,
            above: false,
            ok: true,
        };
        assert_eq!(
            open[0], expected,
            "1000 + 1000 * 1, and 100 + 2000 * 1, from a start 2 behind the intended send"
        );
        assert_eq!(
            (raw.open(), raw.rate(false), raw.rate(true)),
            (&raw.parts[0], &raw.parts[2], &raw.parts[4])
        );
        assert!(
            read(which, &samples(which, 5)).is_ok(),
            "the workload's other seed"
        );
    }
}

/// SAME-SCHEDULE: a file that differs from the tape in one offset, one operation, one class or one count, or
/// that lacks a part, is refused at the line that shows it. Line 3 is the open part's first row, a read of
/// class 1 intended at the part's begin; line 3,003 closes the open part.
#[test]
fn a_file_that_differs_from_the_tape_in_one_place_is_refused_at_its_line() {
    for which in [Which::Volume, Which::Wire] {
        let text = samples(which, 3);
        let (names, [below, above]) = words(which);
        let moved = changed(&text, 3, |line| with_member(line, 0, "1001"));
        assert_eq!(
            refusal(which, &moved),
            (3, "is intended at 1001, and the tape gives 1000".to_owned())
        );
        let other = changed(&text, 3, |line| {
            with_member(line, 3, &format!("\"{above}\""))
        });
        let reason =
            format!("holds the operation {above:?}, and its tape row's key gives {below:?}");
        assert_eq!(refusal(which, &other), (3, reason));
        let other = changed(&text, 3005, |line| {
            with_member(line, 3, &format!("\"{above}\""))
        });
        let reason = format!("holds the operation {above:?}, and its part holds {below:?}");
        assert_eq!(refusal(which, &other), (3005, reason));
        let classed = changed(&text, 3, |line| with_member(line, 4, "2"));
        assert_eq!(
            refusal(which, &classed),
            (3, "holds the class 2, and the tape gives 1".to_owned())
        );
        let short = changed(&text, 3002, |_| None);
        let reason =
            "the part open holds another count of rows than the open section's steady span";
        assert_eq!(refusal(which, &short), (3002, reason.to_owned()));
        let long = changed(&text, 3002, |line| Some(format!("{line}\n{line}")));
        let reason = "stands behind the last row of the open section's steady span";
        assert_eq!(refusal(which, &long), (3003, reason.to_owned()));
        let last = names[4];
        let cut = text
            .find(&format!("{{\"part\":\"{last}\",\"depth\""))
            .unwrap();
        let lines = text[..cut].lines().count();
        assert_eq!(
            refusal(which, &text[..cut]),
            (lines + 1, format!("the file lacks the part {last}"))
        );
        let rate = 3005;
        let cycled = changed(&text, rate, |line| with_member(line, 4, "9"));
        assert!(
            refusal(which, &cycled)
                .1
                .starts_with("holds the class 9, and the tape gives ")
        );
        // A class of the workload at another place of its section's cycle: row 64 of a rate part is the first
        // behind the section's 64 rows, and holds the class of the section's first row.
        let firsts = match which {
            Which::Volume => [3005, 3257, 4259, 4511],
            Which::Wire => [3005, 3257, 3759, 4011],
        };
        let taped = taped(3);
        for (first, section) in firsts.into_iter().zip([
            &taped.saturation,
            &taped.saturation,
            &taped.load,
            &taped.load,
        ]) {
            assert_eq!(section.len(), 64);
            let (at, class) = (first + 64, section[0]);
            let other = (class + 1) % 4;
            let wrapped = changed(&text, at, |line| with_member(line, 4, &other.to_string()));
            let reason = format!("holds the class {other}, and the tape gives {class}");
            assert_eq!(refusal(which, &wrapped), (at, reason));
        }
        let begun = (BEGIN_US + 6_020_010).to_string();
        let late = changed(&text, rate + 1, |line| with_member(line, 0, &begun));
        let (line, reason) = refusal(which, &late);
        assert!(
            line == rate + 1 && reason.contains(", and its start gives "),
            "{reason}"
        );
    }
}

/// A header is refused where it names another half, kind, digest or seed than the workload's, no commit, or facts
/// that differ from the derivation; and a part where its depth, its order in time, its span or its form differs.
#[test]
fn a_file_of_another_workload_or_form_is_refused() {
    let volume = samples(Which::Volume, 3);
    let header = |from: &str, to: &str| {
        let first = volume.lines().next().unwrap();
        assert!(first.contains(from), "{from}");
        refusal(
            Which::Volume,
            &changed(&volume, 1, |line| Some(line.replacen(from, to, 1))),
        )
    };
    let other = other_facts(Which::Volume);
    let reasons = [
        (
            header("\"raw\":\"volume\"", "\"raw\":\"wire\""),
            "is no header of the volume's samples",
        ),
        (
            header("\"kind\":\"io2\"", "\"kind\":\"ebs\""),
            "names another kind than the workload's",
        ),
        (
            header("\"seed\":3", "\"seed\":4"),
            "names a seed that is none of the workload's seeds",
        ),
        (
            header("\"workload_sha256\":\"8", "\"workload_sha256\":\"9"),
            "names another workload file's digest",
        ),
        (
            header(COMMIT, &COMMIT[1..]),
            "names no commit of 40 lowercase hexadecimal digits",
        ),
        (
            header(COMMIT, &COMMIT.to_uppercase()),
            "names no commit of 40 lowercase hexadecimal digits",
        ),
        (
            header(COMMIT, &COMMIT.replacen('0', "g", 1)),
            "names no commit of 40 lowercase hexadecimal digits",
        ),
        (
            header("\"sector_bytes\":512", "\"sector_bytes\":1000"),
            "states a block of 1000 bytes",
        ),
        (
            header("\"sector_bytes\":512", "\"sector_bytes\":256"),
            "states a block of 256 bytes",
        ),
        (
            header("\"sector_bytes\":512", "\"sector_bytes\":8192"),
            "states a block of 8192 bytes",
        ),
        (
            header("262144", "131072"),
            "states 1 commands for the longest object, and the derivation gives 2",
        ),
        (
            header("262144", "524288"),
            "states a largest transfer of 524288 bytes",
        ),
        (
            header("262144", "262143"),
            "states a largest transfer of 262143 bytes",
        ),
        (
            header("262144", "0"),
            "states a largest transfer of 0 bytes",
        ),
        (
            header("\"large_commands\":1", "\"large_commands\":2"),
            "states 2 commands for the longest object, and the derivation gives 1",
        ),
        (header(",\"large_commands\":1", ""), other.as_str()),
        (
            header("\"large_commands\":1", "\"large_commands\":\"1\""),
            other.as_str(),
        ),
        (
            header(
                "\"sector_bytes\":512,\"transfer_bytes\":262144",
                "\"transfer_bytes\":262144,\"sector_bytes\":512",
            ),
            other.as_str(),
        ),
        (
            header(",\"facts\"", ",\"run\":1,\"facts\""),
            "is no header of a raw samples file",
        ),
        (
            header("\"kind\":\"io2\",\"seed\":3", "\"seed\":3,\"kind\":\"io2\""),
            "is no header of a raw samples file",
        ),
    ];
    for ((line, reason), expected) in reasons {
        assert_eq!((line, reason.as_str()), (1, expected));
    }
    let block = changed(&volume, 1, |line| {
        Some(line.replace("\"sector_bytes\":512", "\"sector_bytes\":4096"))
    });
    assert!(
        read(Which::Volume, &block).is_ok(),
        "a block of 4,096 bytes"
    );
    let wire = samples(Which::Wire, 3);
    let counts = changed(&wire, 1, |line| {
        Some(line.replace("[2,2,30,1]", "[2,2,29,1]"))
    });
    let reason = "states the DATA datagrams [2, 2, 29, 1], and the derivation gives [2, 2, 30, 1]";
    assert_eq!(refusal(Which::Wire, &counts), (1, reason.to_owned()));
    let worded = changed(&wire, 1, |line| {
        Some(line.replace("[2,2,30,1]", "[2,2,\"30\",1]"))
    });
    assert_eq!(refusal(Which::Wire, &worded), (1, other_facts(Which::Wire)));
    assert_eq!(
        refusal(Which::Wire, &volume).1,
        "is no header of the wire's samples"
    );
    assert_eq!(
        refusal(Which::Volume, ""),
        (1, "the file is empty".to_owned())
    );
    let part = |at: usize, from: &str, to: &str| {
        assert!(
            volume.lines().nth(at - 1).unwrap().contains(from),
            "line {at} holds {from}"
        );
        refusal(
            Which::Volume,
            &changed(&volume, at, |line| Some(line.replacen(from, to, 1))),
        )
    };
    let reasons = [
        (
            part(2, "\"depth\":0", "\"depth\":1"),
            2,
            "gives the part open the depth 1, and the workload gives 0",
        ),
        (
            part(2, "\"open\"", "\"steady\""),
            2,
            "does not open the part open",
        ),
        (
            part(
                2,
                "\"depth\":0,\"begin_us\":1000",
                "\"begin_us\":1000,\"depth\":0",
            ),
            2,
            "does not open the part open",
        ),
        (
            part(
                3003,
                "\"part\":\"open\",\"end_us\":6021000",
                "\"end_us\":6021000,\"part\":\"open\"",
            ),
            3003,
            "is no row and no closing line of the part open",
        ),
        (
            part(3003, "6021000", "999"),
            3003,
            "the part open closes ahead of its begin",
        ),
        (
            part(3, "[1000,1002,3000", "[1000,1002,1001"),
            3,
            "holds stamps out of their order",
        ),
        (
            part(3005, "[6021010,6021010", "[6021009,6021009"),
            3005,
            "holds stamps out of their order",
        ),
        (
            part(3004, "\"depth\":1", "\"depth\":4"),
            3004,
            "gives the part read-1 the depth 4, and the workload gives 1",
        ),
        (
            part(3004, "6021010", "6020999"),
            3004,
            "begins the part read-1 ahead of the end of the part before it",
        ),
        (
            part(3255, "7021010", "7021009"),
            3255,
            "the part read-1 spans less than saturation_s",
        ),
        (
            part(3003, "6021000", "6000000"),
            3003,
            "the part open closes ahead of a row's end",
        ),
        (
            part(3003, "\"open\"", "\"read\""),
            3003,
            "is no row and no closing line of the part open",
        ),
        (
            part(3, "\"ok\"", "\"lost\""),
            3,
            "holds the outcome \"lost\"",
        ),
        (
            part(3, "\"ok\"", "\"o\\u001bk\\n\""),
            3,
            "holds the outcome \"o\\u{1b}k\\n\"",
        ),
        (
            part(3256, "\"depth\":4", "\"depth\":1"),
            3256,
            "gives the part read the depth 1, and the workload gives 4",
        ),
        (
            part(4510, "\"depth\":4", "\"depth\":2"),
            4510,
            "gives the part write the depth 2, and the workload gives 4",
        ),
        (
            part(3, "[1000,1002", "[1000,999"),
            3,
            "holds stamps out of their order",
        ),
        (part(3, ",\"ok\"]", "]"), 3, "is no row of six members"),
        (
            part(3, "\"read\",1", "\"read\",\"1\""),
            3,
            "is no row of three stamps, an operation, a class and an outcome",
        ),
    ];
    for ((line, reason), at, expected) in reasons {
        assert_eq!((line, reason.as_str()), (at, expected));
    }
    let failed = changed(&volume, 3, |line| Some(line.replace("\"ok\"", "\"error\"")));
    let taken = read(Which::Volume, &failed).unwrap();
    assert!(
        !taken.parts[0].samples[0].ok && taken.parts[0].samples[1].ok,
        "an error row is read"
    );
    let errored = changed(&wire, 3, |line| Some(line.replace("\"ok\"", "\"error\"")));
    assert_eq!(
        refusal(Which::Wire, &errored),
        (3, "holds the outcome \"error\"".to_owned()),
        "the volume's word for a row that failed is none of the wire's"
    );
    // A line holds 4,096 bytes at most: the row at line 3 with spaces between two of its members, which a JSON
    // value may hold.
    let padded = |bytes: usize| {
        changed(&volume, 3, |line| {
            let spaces = " ".repeat(bytes - line.len());
            Some(line.replacen(',', &format!(",{spaces}"), 1))
        })
    };
    assert_eq!(line(&padded(4097), 3).len(), 4097);
    assert_eq!(
        refusal(Which::Volume, &padded(4097)),
        (3, "holds more than 4096 bytes".to_owned()),
        "a line of 4,097 bytes ahead of its line feed"
    );
    assert_eq!(LINE_MAX_BYTES, 4096);
    let whole = read(Which::Volume, &padded(4096));
    assert!(whole.is_ok(), "a line of 4,096 bytes is read: {whole:?}");
    let around = "holds white space around its value";
    let spacings: [fn(&str) -> String; 4] = [
        |line| format!("{line} "),
        |line| format!(" {line}"),
        |line| format!("{line}\r"),
        |line| format!("\t{line}"),
    ];
    for spaced in spacings {
        for at in [1, 2, 3, 3003] {
            let text = changed(&volume, at, |line| Some(spaced(line)));
            assert_eq!(refusal(Which::Volume, &text), (at, around.to_owned()));
        }
    }
    let garbled = changed(&volume, 3, |line| Some(line.replace("\"ok\"]", "\"ok\"")));
    let refused = read(Which::Volume, &garbled).unwrap_err();
    assert!(
        refused.line == 3 && refused.reason.starts_with("is no JSON value: "),
        "{refused}"
    );
    assert_eq!(
        refused.to_string(),
        format!("line 3: {}", refused.reason),
        "a refusal prints its line and its sentence"
    );
    let fault: &dyn std::error::Error = &refused;
    assert_eq!(fault.to_string(), refused.to_string());
    let (at, reason) = refusal(Which::Volume, "{\"raw\":\n");
    assert!(
        at == 1 && reason.starts_with("is no JSON value: "),
        "{reason}"
    );
    let unended = volume.trim_end_matches('\n');
    assert_eq!(refusal(Which::Volume, unended).1, "ends with no line feed");
    let trailed = format!("{volume}[]\n");
    assert_eq!(
        refusal(Which::Volume, &trailed).1,
        "stands behind the last part"
    );
    let unclosed = volume
        .lines()
        .take(3002)
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    assert_eq!(
        refusal(Which::Volume, &unclosed),
        (3003, "the part open is not closed".to_owned())
    );
}

/// A part holds at most the reader's count of rows: the open part's 3,000 rows are read under a limit of 3,000
/// and refused at their last row under one of 2,999.
#[test]
fn a_part_of_more_rows_than_the_limit_is_refused_at_the_row_above_it() {
    let workload = workload();
    let within = |which: Which, text: &str, cap: u64| {
        let opened = Opened::open(which, text.as_bytes(), &workload).unwrap();
        assert_eq!((opened.seed(), opened.commit()), (3, COMMIT));
        let schedule = Schedule::of(&workload, opened.seed()).unwrap();
        opened.read_within(&schedule, cap)
    };
    let wire = samples(Which::Wire, 3);
    assert!(within(Which::Wire, &wire, 3000).is_ok());
    let refused = within(Which::Wire, &wire, 2999).unwrap_err();
    assert_eq!(
        (refused.line, refused.reason.as_str()),
        (3002, "the part open holds more than 2999 rows")
    );
}

/// A rate part holds fewer rows than the reader's count of a part's rows: both raw cases end a rate part that
/// filled the storage of its rows, which holds a part's rows at the most, with no line of the part written. A
/// rate part of 3,001 rows is refused at its last row under a limit of 3,001, the count the cases never
/// write, and at its 3,000th row under a limit of 3,000. The same part is read under a limit of 3,002, one
/// row below the limit, and so is the open part of exactly the limit's 3,000 rows beside it.
#[test]
fn a_rate_part_of_the_limit_s_rows_is_refused_at_its_last_row() {
    let workload = workload();
    let within = |text: &str, cap: u64| {
        let opened = Opened::open(Which::Volume, text.as_bytes(), &workload).unwrap();
        let schedule = Schedule::of(&workload, opened.seed()).unwrap();
        let read = opened
            .read_within(&schedule, cap)
            .map(|raw| raw.parts[4].samples.len());
        read.map_err(|refused| (refused.line, refused.reason))
    };
    let long = drained(2601, 0, 10_021_040);
    assert_eq!(within(&long, 3002), Ok(3001), "a row below the limit");
    let filled = |cap: u64| {
        format!(
            "the part write holds the {cap} rows of a part's storage, and a raw case writes no rate part that filled them"
        )
    };
    assert_eq!(within(&long, 3001), Err((4510 + 3001, filled(3001))));
    assert_eq!(within(&long, 3000), Err((4510 + 3000, filled(3000))));
    let fixture = samples(Which::Volume, 3);
    assert_eq!(
        within(&fixture, 3000),
        Ok(400),
        "an open part of the limit's rows and rate parts below it"
    );
}

/// A rate part holds fewer rows than the storage its raw case reserves for a part, which the reader computes
/// as the cases do: 300,000 rows for each second of `saturation_s` and a part's rows at the most, or the open
/// part's rows where those are more, or, on the volume, the commands of the queue where those are more. A
/// case ends a rate part that filled that storage with no line of the part written. For the fixture workload
/// of one second the storage holds 300,000 rows: a last part of 300,000 rows is refused at its last row, on
/// the volume and on the wire, and one of 299,999 rows is read. The storage follows the workload's
/// `saturation_s`: for the workload of two seconds it holds 600,000 rows, so a last part of 300,000 rows,
/// each further row started a microsecond ahead of the end of the part's two seconds at 14,021,040, is read
/// on both, where a reader that hands `storage` one second refuses it at its last row.
#[test]
fn a_rate_part_of_the_rows_a_raw_case_stores_is_refused_at_its_last_row() {
    assert_eq!(ROWS_PER_SECOND, 300_000);
    assert_eq!(
        [
            storage(Which::Volume, 1, 3000, 4),
            storage(Which::Wire, 1, 3000, 4),
            storage(Which::Volume, 2, 3000, 4),
            storage(Which::Volume, 1, 400_000, 4),
            storage(Which::Wire, 1, 400_000, 4),
            storage(Which::Volume, 1, 0, 1024),
            storage(Which::Volume, 111, 3000, 4),
            storage(Which::Volume, 112, 3000, 4),
            storage(Which::Wire, 86_400, COUNT_MAX, 4),
        ],
        [
            300_000, 300_000, 600_000, 400_000, 400_000, 300_000, 33_300_000, COUNT_MAX, COUNT_MAX
        ],
        "the rows a case reserves for a part"
    );
    for (which, first, rows) in [(Which::Volume, 4510, 400), (Which::Wire, 4010, 800)] {
        let name = words(which).0[4];
        let part = |extra: usize| {
            let text = drained_of(which, extra, 0, 10_021_040);
            let read = read(which, &text).map(|raw| raw.rate(true).samples().len());
            read.map_err(|refused| (refused.line, refused.reason))
        };
        assert_eq!(part(299_999 - rows), Ok(299_999), "a row below the storage");
        let reason = format!(
            "the part {name} holds the 300000 rows of a part's storage, and a raw case writes no rate part that filled them"
        );
        assert_eq!(part(300_000 - rows), Err((first + 300_000, reason)));
        let long = drained_for(which, 2, 300_000 - rows, 0, 14_021_040);
        let read = read_for(which, &long, &workload_for(2));
        let read = read.map(|raw| raw.rate(true).samples().len());
        assert_eq!(
            read.map_err(|refused| (refused.line, refused.reason)),
            Ok(300_000),
            "half the storage of two seconds"
        );
    }
}

/// A rate part spans `saturation_s` or longer: a part whose last row ends 200 milliseconds behind its second and
/// that closes behind that row is read, with its 401 rows and its span of 1.25 seconds.
#[test]
fn a_rate_part_that_drains_behind_its_span_is_read() {
    let raw = read(Which::Volume, &drained(1, 200_001, 10_271_040)).unwrap();
    let part = raw.rate(true);
    assert_eq!(
        (part.samples.len(), part.end_us - part.begin_us),
        (401, 1_250_000)
    );
    assert_eq!(part.samples[400].end_us - part.begin_us, 1_200_000);
}

/// The room of the open part's rows is reserved once, behind the part's first row, by a reservation that can
/// fail. The fixture's open part holds 3,000 rows, 72,000 bytes of samples. A file whose header and opening
/// line state that part and that holds no row, ended there or closed there, is refused at line 3 with fewer
/// bytes asked of the allocator than those rows take: nothing is reserved for rows the file does not hold.
/// The whole file asks for those bytes and is read. Under an allocator that refuses a request of those bytes,
/// the whole file is refused at its first row with the reader's sentence, where a reservation that cannot
/// fail would end the process.
#[test]
fn the_open_part_s_rows_are_reserved_behind_its_first_row_and_refused_without_memory() {
    let workload = workload();
    let text = samples(Which::Volume, 3);
    let stated = 3000 * size_of::<Sample>();
    assert_eq!(stated, 72_000);
    let read_under = |text: &str, limit: usize| {
        let opened = Opened::open(Which::Volume, text.as_bytes(), &workload).unwrap();
        let schedule = Schedule::of(&workload, opened.seed()).unwrap();
        assert_eq!(schedule.open().len(), 3000);
        let (read, bytes) = asked(|| limited(limit, || opened.read(&schedule)));
        (
            read.map_err(|refused| (refused.line, refused.reason)),
            bytes,
        )
    };
    let opening: String = text
        .lines()
        .take(2)
        .map(|line| format!("{line}\n"))
        .collect();
    let closed = format!("{opening}{}\n", line(&text, 3003));
    let short = "the part open holds another count of rows than the open section's steady span";
    for (rowless, reason) in [(&opening, "the part open is not closed"), (&closed, short)] {
        let (read, bytes) = read_under(rowless, usize::MAX);
        assert_eq!(read.map(|_| ()), Err((3, reason.to_owned())));
        assert!(
            bytes < stated,
            "{bytes} bytes asked for a part of no row, whose stated rows take {stated}"
        );
    }
    let (read, bytes) = read_under(&text, usize::MAX);
    assert!(read.is_ok() && bytes >= stated, "{bytes} bytes asked");
    let (read, _) = read_under(&text, stated - 1);
    let reason = "the part open finds no memory for its 3000 rows";
    assert_eq!(read.map(|_| ()), Err((3, reason.to_owned())));
}

/// A rate part's rows take their room as they are read, by a reservation that can fail. The fixture's last part
/// with 2,049 rows, of the 300,000 a raw case stores of it, holds 2,048 rows in the room it has taken and asks
/// at its 2,049th row for the room of 4,096, the doubling a `Vec` grows by: 98,304 bytes, the largest request
/// of the file's read. Under an allocator that takes a request of those bytes the file is read. Under one that
/// refuses it the file is refused at that row with the reader's sentence and the rows the part holds, where a
/// growth that cannot fail would end the process.
#[test]
fn a_rate_part_s_rows_take_their_room_as_they_are_read_and_are_refused_without_memory() {
    let workload = workload();
    let doubled = 4096 * size_of::<Sample>();
    assert_eq!(doubled, 98_304);
    for (which, first, rows) in [(Which::Volume, 4510, 400), (Which::Wire, 4010, 800)] {
        let name = words(which).0[4];
        let text = drained_of(which, 2049 - rows, 0, 10_021_040);
        let read_under = |limit: usize| {
            let opened = Opened::open(which, text.as_bytes(), &workload).unwrap();
            let schedule = Schedule::of(&workload, opened.seed()).unwrap();
            let read = limited(limit, || opened.read(&schedule));
            let rows = read.map(|raw| raw.rate(true).samples().len());
            rows.map_err(|refused| (refused.line, refused.reason))
        };
        assert_eq!(read_under(doubled), Ok(2049), "the part's rows find room");
        let reason = format!("the part {name} finds no memory for more rows than its 2048");
        assert_eq!(read_under(doubled - 1), Err((first + 2049, reason)));
    }
}

/// The ends of a part's rows in flight take their room once, at the part's first row, by a reservation that can
/// fail: the room of the ceiling's ends, which on the wire's open part are the 1,024 slots of a pinger, 8,192
/// bytes. Under an allocator that refuses a request of those bytes the wire's file is refused at its first row
/// with the reader's sentence on the rows in flight. Under one that takes them and refuses the 72,000 bytes of
/// the open part's rows, the same row is refused for its rows: the flight's room is asked for first.
///
/// The flight by itself: a first row that passes the ceiling is refused with nothing asked of the allocator; a
/// first row whose room is refused is not taken and leaves the flight with no row and no room; the row that
/// finds room asks for the bytes of the ceiling's ends, and the 1,023 rows that fill the ceiling behind it ask
/// for none. The row above the ceiling is refused, and its end is not held.
#[test]
fn the_rows_in_flight_take_their_room_at_a_part_s_first_row_and_are_refused_without_memory() {
    let workload = workload();
    let text = samples(Which::Wire, 3);
    let ends = SLOTS as usize * size_of::<Reverse<u64>>();
    assert_eq!(ends, 8192);
    let read_under = |limit: usize| {
        let opened = Opened::open(Which::Wire, text.as_bytes(), &workload).unwrap();
        let schedule = Schedule::of(&workload, opened.seed()).unwrap();
        let read = limited(limit, || opened.read(&schedule));
        read.map(|_| ())
            .map_err(|refused| (refused.line, refused.reason))
    };
    let flying = "the part open finds no memory for its rows in flight, 1024 at the most";
    assert_eq!(read_under(ends - 1), Err((3, flying.to_owned())));
    let rows = "the part open finds no memory for its 3000 rows";
    assert_eq!(read_under(ends), Err((3, rows.to_owned())));
    assert_eq!(read_under(usize::MAX), Ok(()));

    let mut flight = Flight {
        ceiling: SLOTS,
        ends: BinaryHeap::new(),
    };
    let (over, bytes) = asked(|| flight.takes(0, 9, SLOTS + 1));
    assert_eq!((over, bytes), (Err(Grounded::Full(0)), 0));
    let unheld = limited(ends - 1, || flight.takes(0, 9, 1));
    assert_eq!(unheld, Err(Grounded::Unheld));
    assert_eq!((flight.ends.len(), flight.ends.capacity()), (0, 0));
    let (taken, bytes) = asked(|| limited(ends, || flight.takes(0, 9, 1)));
    assert_eq!((taken, bytes), (Ok(()), ends));
    let (filled, bytes) = asked(|| (1..SLOTS).all(|_| flight.takes(0, 9, 1).is_ok()));
    assert!(filled, "the ceiling's rows are taken");
    assert_eq!(bytes, 0, "the rows behind the first ask for no room");
    assert_eq!(flight.takes(0, 9, 1), Err(Grounded::Full(SLOTS)));
    assert_eq!(
        flight.ends.len() as u64,
        SLOTS,
        "the refused row's end is not held"
    );
}

/// A rate part spans the workload's `saturation_s` or longer: with two seconds, the fixture of two seconds is
/// read, and a part that closes a microsecond short of them is refused, on the volume and on the wire. The depth
/// of a part is the workload's on the wire as on the volume.
#[test]
fn a_rate_part_spans_the_workload_s_saturation_span() {
    let two = workload_for(2);
    for which in [Which::Volume, Which::Wire] {
        let text = samples_for(which, 3, 2);
        let raw = read_for(which, &text, &two).unwrap();
        let spans: Vec<u64> = raw.parts[1..]
            .iter()
            .map(|part| part.end_us - part.begin_us)
            .collect();
        assert_eq!(spans, [2_000_000; 4]);
        let (names, _) = words(which);
        let name = names[1];
        assert!(text.lines().nth(3254).unwrap().contains("8021010"));
        let short = changed(&text, 3255, |line| Some(line.replace("8021010", "8021009")));
        let refused = read_for(which, &short, &two).unwrap_err();
        let reason = format!("the part {name} spans less than saturation_s");
        assert_eq!((refused.line, refused.reason), (3255, reason));
        let single = read_for(which, &samples(which, 3), &two).unwrap_err();
        assert_eq!(single.reason, "names another workload file's digest");
        let name = names[2];
        let shallow = changed(&text, 3256, |line| {
            Some(line.replace("\"depth\":4", "\"depth\":3"))
        });
        let refused = read_for(which, &shallow, &two).unwrap_err();
        let reason = format!("gives the part {name} the depth 3, and the workload gives 4");
        assert_eq!((refused.line, refused.reason), (3256, reason));
    }
}

/// Opens the header a raw case of `which` writes, with the facts `facts`, for the fixture workload whose large
/// object holds `body` bytes: the header names that workload's digest and the digests of its plan and of its
/// tape of seed 3. Returns the refusal as it is printed.
fn sized(which: Which, body: u64, facts: &str) -> Result<(), String> {
    sized_at(which, 4, body, facts)
}

/// [`sized`] for the fixture workload at the depth `concurrency`.
fn sized_at(which: Which, concurrency: u64, body: u64, facts: &str) -> Result<(), String> {
    let depth = format!("\"concurrency\":{concurrency}");
    let sized = WORKLOAD
        .replace("241011", &body.to_string())
        .replace("\"concurrency\":4", &depth);
    let workload = Workload::read(sized.as_bytes()).expect("the workload reads");
    let plan = plan_text(concurrency, 1).replace("241011", &body.to_string());
    let half = match which {
        Which::Volume => "volume",
        Which::Wire => "wire",
    };
    let header = format!(
        "{{\"raw\":\"{half}\",\"kind\":\"io2\",\"seed\":3,\"workload_sha256\":\"{}\",\"built_from\":\"{COMMIT}\",\"facts\":{{{facts},{PATCHED},\"plan_sha256\":\"{}\",\"tape_sha256\":\"{}\"}}}}\n",
        workload.sha256(),
        sha256::hex(plan.as_bytes()),
        tape_sha256(&workload, 3)
    );
    let opened = Opened::open(which, header.as_bytes(), &workload);
    opened.map(|_| ()).map_err(|refused| refused.to_string())
}

/// The header of a workload whose object is too long to round to the device's block or to count in datagrams is
/// refused with a sentence, as the two cases refuse such a plan. An object of `u64::MAX` bytes with its 48
/// bytes of metadata passes `u64` in its sum, on both files. One whose sum is `u64::MAX` is counted on the
/// wire, where it is longer than a stripe, and rounds to no block on the volume. Each header holds the facts in
/// their whole form.
#[test]
fn a_workload_with_an_object_too_long_to_round_is_refused() {
    let unrounded = "line 1: belongs to a workload with an object too long to round";
    let geometry = "\"sector_bytes\":512,\"transfer_bytes\":262144,\"large_commands\":1";
    let counts = "\"data_datagrams\":[2,2,30,1]";
    for (which, facts) in [(Which::Volume, geometry), (Which::Wire, counts)] {
        assert_eq!(sized(which, u64::MAX, facts), Err(unrounded.to_owned()));
    }
    let summed = u64::MAX - 48;
    assert_eq!(
        sized(Which::Volume, summed, geometry),
        Err(unrounded.to_owned()),
        "a sum of u64::MAX rounds to no block of 512 bytes"
    );
    let longer = "line 1: belongs to a workload with an object of 2251799813685248 DATA datagrams, more than the 64 of a stripe of the raw wire case";
    assert_eq!(sized(Which::Wire, summed, counts), Err(longer.to_owned()));
}

/// An accepted file gives each part by its role, at the workload's concurrency of 4 and at a concurrency of 1,
/// where the two rate parts of an operation share their depth: the open part and the rate parts at depth
/// `concurrency` are the parts of those names in the file, each with the count of rows the fixture gives that
/// name alone. Every row it gives carries its operation and its class: a read or a hit in the two parts that
/// follow the saturation section and a write or a fill in the two that follow the load section, each with the
/// class of its section's row in the cycle, and in the open part the tape's 2,211 reads and 789 writes.
#[test]
fn an_accepted_file_gives_each_part_by_its_role() {
    for concurrency in [4, 1] {
        let workload = workload_at(concurrency, 1);
        for (which, names, rows) in [
            (
                Which::Volume,
                ["open", "read-1", "read", "write-1", "write"],
                [3000, 250, 1000, 250, 400],
            ),
            (
                Which::Wire,
                ["open", "hit-1", "hit", "fill-1", "fill"],
                [3000, 250, 500, 250, 800],
            ),
        ] {
            let text = samples_at(which, 3, (concurrency, 1));
            let raw = read_for(which, &text, &workload).unwrap();
            assert_eq!(raw.which(), which);
            assert_eq!(raw.header(), line(&text, 1));
            let role = |part: &Part| (part.name(), part.depth(), part.samples().len());
            let held: Vec<_> = raw.parts().iter().map(role).collect();
            let depths = [0, 1, concurrency, 1, concurrency];
            let expected: Vec<_> = (0..5).map(|at| (names[at], depths[at], rows[at])).collect();
            assert_eq!(held, expected, "concurrency {concurrency}");
            assert_eq!(role(raw.open()), (names[0], 0, 3000));
            assert_eq!(role(raw.rate(false)), (names[2], concurrency, rows[2]));
            assert_eq!(role(raw.rate(true)), (names[4], concurrency, rows[4]));
            let begun = format!(
                "{{\"part\":\"{}\",\"depth\":{concurrency},\"begin_us\":{}{}}}",
                names[4],
                raw.rate(true).begin_us(),
                bound(which)
            );
            assert!(text.lines().any(|line| line == begun), "{begun}");
            assert_eq!(raw.rate(true).end_us(), 10_021_040);
            // Each row an accepted file gives carries its part's operation and its tape row's class, as this
            // file reads the tape: a rate part's rows follow their section in a cycle.
            let taped = taped(3);
            let cycles = [
                &taped.saturation,
                &taped.saturation,
                &taped.load,
                &taped.load,
            ];
            for (at, cycle) in (1..).zip(cycles) {
                let part = &raw.parts()[at];
                for (k, row) in part.samples().iter().enumerate() {
                    let given = (row.above(), usize::from(row.class()));
                    let taped = (at > 2, cycle[k % cycle.len()]);
                    assert_eq!(given, taped, "row {k} of the part {}", part.name());
                }
            }
            let open: Vec<_> = raw.open().samples().iter().collect();
            let given: Vec<_> = open
                .iter()
                .map(|row| (row.above(), usize::from(row.class())))
                .collect();
            let rows: Vec<_> = taped.open.iter().map(|row| (row.1, row.2)).collect();
            assert_eq!(given, rows, "the open part's operations and classes");
            let writes = open.iter().filter(|row| row.above()).count();
            assert_eq!((open.len() - writes, writes), (2211, 789));
        }
    }
}

/// A file is read against the tape its header names. A file of seed 5 whose header names seed 3 opens, and is
/// refused at line 1 against the tape of seed 5, which its rows follow; against the tape of seed 3 it is
/// refused at line 1 as well, since its header holds the digest of seed 5's tape. A file whose header names the
/// workload of two seconds is refused at line 1 against the tape of the
/// workload of one second, and its parts of one second are short against the workload it was opened for.
#[test]
fn a_file_is_read_against_the_tape_of_its_header_s_workload_and_seed() {
    let (one, two) = (workload(), workload_for(2));
    let other = "is read against the tape of another workload or seed than its header names";
    for which in [Which::Volume, Which::Wire] {
        let against = |text: &str, opened_for: &Workload, taped: (&Workload, u64)| {
            let opened = Opened::open(which, text.as_bytes(), opened_for).unwrap();
            let schedule = Schedule::of(taped.0, taped.1).unwrap();
            let read = opened.read(&schedule);
            read.map(|_| ())
                .map_err(|refused| (refused.line, refused.reason))
        };
        let fifth = samples(which, 5);
        assert_eq!(against(&fifth, &one, (&one, 5)), Ok(()));
        let relabeled = changed(&fifth, 1, |line| {
            Some(line.replacen("\"seed\":5", "\"seed\":3", 1))
        });
        assert_eq!(
            against(&relabeled, &one, (&one, 5)),
            Err((1, other.to_owned()))
        );
        let ran = "was run by another tape than the one of its workload and seed";
        assert_eq!(
            against(&relabeled, &one, (&one, 3)),
            Err((1, ran.to_owned())),
            "the header names the tape of seed 5"
        );
        let short = changed(&samples(which, 3), 1, |_| {
            Some(line(&samples_for(which, 3, 2), 1).to_owned())
        });
        assert_eq!(against(&short, &two, (&one, 3)), Err((1, other.to_owned())));
        let name = if which == Which::Volume {
            "read-1"
        } else {
            "hit-1"
        };
        let reason = format!("the part {name} spans less than saturation_s");
        assert_eq!(against(&short, &two, (&two, 3)), Err((3255, reason)));
    }
}

/// A rate part holds at most its depth of rows in flight, a row from its start up to its end. At depth 1 a row
/// that ends as the next starts is read, and one that ends a microsecond later is refused at that next row.
/// At depth 4 four rows in flight together that end out of the order they started are read, and a fifth row
/// that starts with those four in flight is refused. A row that ended leaves its room while an older row is
/// still in flight. On the wire, whose rows start one behind another, one slow row among rows that end is
/// read, and four slow rows, each started behind a row that ended, refuse the row that starts with the four
/// in flight, at line 3,264. On the volume the rows start in batches of four. A slow row of the first batch is
/// still in flight when the second batch starts, so that batch's fourth row, at line 3,264, starts with four
/// in flight and is refused. Of the four slow rows the last, the second batch's third row at line 3,263,
/// starts with the three before it and the batch's second row in flight and is refused. Line 3,005 is the
/// first row of the part at depth 1 and line 3,257 the first of the part at depth 4.
#[test]
fn a_rate_part_holds_at_most_its_depth_of_rows_in_flight() {
    for (which, single, rate, slowed_at) in [
        (Which::Volume, "read-1", "read", [Some(3264), Some(3263)]),
        (Which::Wire, "hit-1", "hit", [None, Some(3264)]),
    ] {
        let text = samples(which, 3);
        let second = stamps(line(&text, 3006))[1];
        let touching = ended(&text, 3005, second);
        assert!(
            read(which, &touching).is_ok(),
            "a row ends as the next starts"
        );
        let reason = format!("starts with the 1 rows of the part {single} in flight");
        assert_eq!(
            refusal(which, &ended(&text, 3005, second + 1)),
            (3006, reason)
        );
        let fifth = stamps(line(&text, 3261))[1];
        let with_ends = |ends: [u64; 4]| {
            let rows = (3257..).zip(ends);
            rows.fold(text.clone(), |text, (at, end_us)| ended(&text, at, end_us))
        };
        let four = with_ends([fifth, fifth - 2, fifth, fifth - 1]);
        assert!(read(which, &four).is_ok(), "four rows in flight at depth 4");
        let reason = format!("starts with the 4 rows of the part {rate} in flight");
        assert_eq!(
            refusal(which, &with_ends([fifth + 1; 4])),
            (3261, reason.clone())
        );
        // A slow row ends as the eighth row behind it starts, so it stays in flight while the seven rows
        // between start. On the wire each of the seven ends ahead of the next: more rows than the depth take
        // the room the rows that ended left, with the oldest row still in flight.
        let slow = |rows: &[usize]| {
            rows.iter().fold(text.clone(), |text, &at| {
                let eighth = stamps(line(&text, at + 8))[1];
                ended(&text, at, eighth)
            })
        };
        let full = |at: Option<usize>| at.map(|at| (at, reason.clone()));
        let refused = |text: &str| {
            let refused = read(which, text).err();
            refused.map(|refused| (refused.line, refused.reason))
        };
        assert_eq!(
            refused(&slow(&[3257])),
            full(slowed_at[0]),
            "one slow row and the seven rows behind it"
        );
        assert_eq!(
            refused(&slow(&[3257, 3259, 3261, 3263])),
            full(slowed_at[1]),
            "four slow rows in flight"
        );
    }
}

/// A volume's rate part holds none of its first rows, the part's depth of them, ended ahead of the start of
/// the last of them: the raw volume case starts the depth's rows ahead of the part's first pick of
/// completions. The fixture's part `read`, at depth 4, starts its first four rows at its begin, at the lines
/// 3,257 to 3,260, and ends them 2,000 microseconds behind it. With the fourth row started as the three
/// before it end, the file is read: a row that ends in the microsecond of the depth-th start is one the case
/// can write. With one of the three rows ahead of it ended a microsecond sooner, each of them in turn, the
/// file is refused at the fourth row's line, where the reader first holds that start.
#[test]
fn a_volume_s_rate_part_ends_no_row_ahead_of_the_start_of_its_depth_th_row() {
    let text = samples(Which::Volume, 3);
    let [_, begin, end] = stamps(line(&text, 3257));
    assert_eq!(stamps(line(&text, 3260)), [begin, begin, end]);
    // The fourth row starts as the first three end, and ends as the second batch starts.
    let next = stamps(line(&text, 3261))[1];
    let edge = changed(&text, 3260, |line| with_stamps(line, [end, end, next]));
    let read = read(Which::Volume, &edge);
    assert!(read.is_ok(), "three ends at the fourth start: {read:?}");
    let reason = "starts behind the end of a row of the part read as one of its first 4 rows, which the raw volume case starts ahead of the part's first pick of completions";
    for early in 3257..=3259 {
        assert_eq!(
            refusal(Which::Volume, &ended(&edge, early, end - 1)),
            (3260, reason.to_owned()),
            "the row at line {early} ends ahead of the fourth start"
        );
    }
}

/// The trace of a run that kept one row in flight is no part of a volume at depth 4: the fixture's part
/// `read` with its rows one behind another, each ended ahead of the next one's start, is refused at its
/// fourth row, line 3,260, the first line at which the reader holds the start of the depth-th row, and so is
/// its part `write`, at line 4,514. The
/// part's rows keep their count, their classes and the part's span, and no two of them are in flight, so
/// no other rule of the reader refuses the file. The same trace is a part the reader takes at depth 1, as
/// the fixture's part `read-1` holds it, and on the wire at depth 4, as the fixture's part `hit` holds it:
/// the wire's pinger may leave fewer rows than its depth in flight.
#[test]
fn a_volume_s_rate_part_of_rows_one_behind_another_is_refused_at_its_depth_th_row() {
    let text = serial("read");
    let (first, second) = (stamps(line(&text, 3257)), stamps(line(&text, 3258)));
    assert!(
        first[2] < second[1],
        "the first row ends ahead of the second"
    );
    let reason = "starts behind the end of a row of the part read as one of its first 4 rows, which the raw volume case starts ahead of the part's first pick of completions";
    assert_eq!(refusal(Which::Volume, &text), (3260, reason.to_owned()));
    let reason = reason.replace("the part read", "the part write");
    assert_eq!(refusal(Which::Volume, &serial("write")), (4514, reason));
    for (which, at) in [(Which::Volume, 3005), (Which::Wire, 3257)] {
        let text = samples(which, 3);
        let (first, second) = (stamps(line(&text, at)), stamps(line(&text, at + 1)));
        assert!(
            first[2] < second[1],
            "the fixture's rows one behind another"
        );
        assert!(read(which, &text).is_ok());
    }
}

/// `text` without its lines `dropped`, counted from 1.
fn without(text: &str, dropped: std::ops::RangeInclusive<usize>) -> String {
    let kept = text.lines().enumerate();
    let kept = kept.filter(|(index, _)| !dropped.contains(&(index + 1)));
    kept.map(|(_, line)| format!("{line}\n")).collect()
}

/// A volume's rate part that holds a row holds its depth of rows or more: the raw volume case starts the
/// depth's rows ahead of the part's first pick of completions. The fixture's part `read`, at depth 4, with
/// its first three rows alone is refused at its closing line, which then stands at line 3,260; with its
/// first four rows alone, its depth, and with no row it is read. A part with no row is one whose first turn
/// began at or behind its span's end. The wire's part `hit` with its first three rows alone is read: the
/// wire's parts have no floor.
#[test]
fn a_volume_s_rate_part_of_fewer_rows_than_its_depth_is_refused_at_its_closing_line() {
    // The part's rows stand from line 3,257 on, 1,000 of them on the volume and 500 on the wire.
    let first = |which: Which, rows: usize, held: usize| {
        let text = without(&samples(which, 3), 3257 + held..=3256 + rows);
        let read = read(which, &text).map(|raw| raw.rate(false).samples().len());
        read.map_err(|refused| (refused.line, refused.reason))
    };
    let reason = "closes the part read with 3 rows, and the raw volume case starts the part's depth of 4 ahead of its first pick of completions";
    assert_eq!(
        first(Which::Volume, 1000, 3),
        Err((3260, reason.to_owned()))
    );
    assert_eq!(first(Which::Volume, 1000, 4), Ok(4));
    assert_eq!(first(Which::Volume, 1000, 0), Ok(0));
    assert_eq!(first(Which::Wire, 500, 3), Ok(3));
}

/// The wire's open part holds at most 1,024 rows in flight at a row's start, the exchanges a pinger holds at
/// once. The fixture's first open rows are made a burst that starts together and ends 999,999 microseconds
/// later, inside the wire case's loss second, so no row of it is lost, and each row behind them ends as the
/// next starts. With the first 1,023 rows made so, the row behind them starts with 1,023 in flight, and the
/// file is read. With the first 1,024 made so, the 1,025th, at line 1,027, starts with 1,024 in flight, and
/// the file is refused at that line.
#[test]
fn the_wire_s_open_part_holds_at_most_a_pinger_s_slots_of_rows_in_flight() {
    assert_eq!(SLOTS, 1024);
    let read = read(Which::Wire, &held_open(Which::Wire, 4, 1023));
    let read = read.expect("a burst of 1,023 rows is read");
    let rows = read.open().samples();
    let behind = rows[1023].start_us();
    let flying = |row: &&Sample| row.ok() && row.start_us() <= behind && behind < row.end_us();
    assert_eq!(
        rows[..1023].iter().filter(flying).count(),
        1023,
        "1,023 exchanges that end ok are in flight at the start of the row behind them"
    );
    assert_eq!(
        refusal(Which::Wire, &held_open(Which::Wire, 4, 1024)),
        (
            1027,
            "starts with the 1024 rows of the part open in flight".to_owned()
        )
    );
}

/// The volume's open part holds at most the commands of the queue the raw volume case asks for in flight at a
/// row's start, since a row takes a command or more: four commands for each object of the workload's
/// `concurrency` and 64 at least, so 64 at the fixture's concurrency of 4 and 68 at a concurrency of 17. The
/// fixture's first open rows are made to end at the part's end, and each row behind them ends as the next
/// starts. With a row fewer than the queue's commands made so, each row behind them starts with that many in
/// flight, and the file is read. With the queue's count of rows made so, the row behind them, at line 67 or
/// 71, starts with the queue's count in flight, and the file is refused at that line; so is the file whose
/// every open row ends at the part's end, at the same row.
#[test]
fn the_volume_s_open_part_holds_at_most_the_commands_of_the_case_s_queue_in_flight() {
    assert_eq!((QUEUE, QUEUE_PER_OBJECT), (64, 4));
    assert_eq!(
        [queue(1), queue(4), queue(16), queue(17), queue(1024)],
        [64, 64, 64, 68, 4096],
        "the commands the raw volume case asks its driver to hold"
    );
    for (concurrency, held) in [(4, 64), (17, 68)] {
        let workload = workload_at(concurrency, 1);
        let taken = |rows: usize| {
            let text = held_open(Which::Volume, concurrency, rows);
            let read = read_for(Which::Volume, &text, &workload).map(|_| ());
            read.map_err(|refused| (refused.line, refused.reason))
        };
        assert_eq!(
            taken(held - 1),
            Ok(()),
            "a row fewer than the queue's commands in flight at depth {concurrency}"
        );
        let reason = format!("starts with the {held} rows of the part open in flight");
        assert_eq!(taken(held), Err((held + 3, reason.clone())));
        assert_eq!(
            taken(3000),
            Err((held + 3, reason)),
            "every open row ends at the part's end"
        );
    }
}

/// A row of the volume's open part takes the commands of its class at the header's block and transfer, and the
/// raw volume case starts it only where the queue has a free entry for each of them. At the fixture's transfer
/// of 256 KiB every class takes one command; at a transfer of 128 KiB the class of the 241,059-byte object
/// takes two. With the first 63 open rows ended at the part's end, in a queue of 64, the rows of one command
/// behind them are read and the first row of two commands behind them is refused at its line: 63 commands or
/// more are held and it takes two. The same file under the fixture's transfer, where that row takes one
/// command, is read, and so is the file of the shorter transfer with 62 rows held, whose rows of two commands
/// start with 62 in flight.
#[test]
fn a_row_of_the_volume_s_open_part_takes_its_class_s_commands_of_the_queue() {
    let whole = "\"transfer_bytes\":262144,\"large_commands\":1";
    let split = "\"transfer_bytes\":131072,\"large_commands\":2";
    let taken = |rows: usize, facts: &str| {
        let text = held_open(Which::Volume, 4, rows);
        assert!(text.contains(whole), "the fixture's facts");
        let read = read(Which::Volume, &text.replacen(whole, facts, 1)).map(|_| ());
        read.map_err(|refused| (refused.line, refused.reason))
    };
    // The first open row behind the 63 held ones whose class is the long object's, and the rows between.
    let text = held_open(Which::Volume, 4, 63);
    let class = |at: usize| line(&text, at).split(',').nth(4).map(str::to_owned);
    let long = (66..3003).find(|at| class(*at).as_deref() == Some("2"));
    let long = long.expect("a row of the long object behind the held rows");
    assert!(long > 66, "a row of one command starts ahead of it");
    assert_eq!(taken(63, whole), Ok(()), "each row takes one command");
    let reason = "takes 2 commands and starts with 63 rows of the part open in flight, a command or more each, in a queue of 64 commands";
    assert_eq!(taken(63, split), Err((long, reason.to_owned())));
    assert_eq!(
        taken(62, split),
        Ok(()),
        "62 rows in flight and a row of two commands fill the queue"
    );
}

/// The rows of a part stand in the order they started. Two rows of a part at depth 4 that exchange their stamps,
/// the first ended ahead of the second's start, are refused at the second: the part's eighth and ninth rows,
/// at the lines 3,264 and 3,265, which on the volume are the last row of its second batch and the first of
/// its third. An open row that starts in the microsecond
/// of the row behind it is read, and one that starts a microsecond later is refused at the row behind it.
#[test]
fn the_rows_of_a_part_stand_in_the_order_they_started() {
    let reason = "starts ahead of the row before it";
    for which in [Which::Volume, Which::Wire] {
        let text = samples(which, 3);
        let (first, second) = (stamps(line(&text, 3264)), stamps(line(&text, 3265)));
        assert!(
            first[2] < second[1],
            "the first row ends ahead of the second"
        );
        let exchanged = changed(&text, 3264, |line| with_stamps(line, second));
        let exchanged = changed(&exchanged, 3265, |line| with_stamps(line, first));
        assert_eq!(refusal(which, &exchanged), (3265, reason.to_owned()));
        let [intended, _, end] = stamps(line(&text, 3));
        let next = stamps(line(&text, 4))[1];
        let started = |start: u64| {
            changed(&text, 3, |line| {
                with_stamps(line, [intended, start, end.max(start)])
            })
        };
        assert!(
            read(which, &started(next)).is_ok(),
            "two rows start together"
        );
        assert_eq!(refusal(which, &started(next + 1)), (4, reason.to_owned()));
    }
}

/// A row's latency runs from its intended send to its end and holds the wait ahead of a late start: an open row
/// that waits more than an hour for its start and then lasts 100 microseconds is read with a latency of
/// `u32::MAX` microseconds and with one of a microsecond more, on the volume and on the wire. A row that failed
/// behind such a wait is read as not `ok`, the wire's a second behind its start.
#[test]
fn a_row_s_latency_holds_its_wait_ahead_of_a_late_start() {
    let most = u64::from(u32::MAX);
    for (which, failed, span) in [
        (Which::Volume, "error", 100),
        (Which::Wire, "lost", 1_000_000),
    ] {
        for latency in [most, most + 1] {
            let raw = read(which, &delayed(which, latency - 100, 100)).unwrap();
            let last = raw.open().samples()[2999];
            assert_eq!((last.latency_us(), last.ok()), (latency, true));
            assert_eq!(last.end_us(), BEGIN_US + 5_998_000 + latency);
            let text = changed(&delayed(which, latency - span, span), 3002, |line| {
                Some(line.replace("\"ok\"", &format!("\"{failed}\"")))
            });
            let last = read(which, &text).unwrap().open().samples()[2999];
            assert_eq!((last.latency_us(), last.ok()), (latency, false));
        }
    }
}

/// A part keeps the largest start of a row behind its intended send, over its rows of either outcome. The
/// fixture's open rows start two microseconds behind their intended sends and its rate rows at them, so the
/// open part keeps 2 and each rate part 0. An open row ahead of the last that starts nine microseconds behind
/// its intended send gives 9 with every row behind it at 2, so the figure is the largest and not the last row's,
/// for a read or a hit and for a write or a fill alike;
/// the last open row gives its own wait where that is longer, one of more than an hour among them, also where
/// the row failed.
#[test]
fn a_part_keeps_the_longest_wait_of_a_row_for_its_start() {
    let waits = |text: &str, which: Which| {
        let raw = read(which, text).unwrap();
        let waits = raw.parts().iter().map(Part::start_lag_us);
        waits.collect::<Vec<u64>>()
    };
    let open = taped(3).open;
    // The first open row of each operation that the next follows seven microseconds or more behind: it can
    // start nine behind its intended send and still at or ahead of the next row's start.
    let gapped = |above: bool| {
        let roomy = |at: &usize| open[*at].1 == above && open[at + 1].0 - open[*at].0 >= 7;
        let found = (0..open.len() - 1).find(roomy);
        found.expect("an open row of the operation with seven microseconds to the next")
    };
    let early = [gapped(false), gapped(true)];
    for (which, failed, span) in [
        (Which::Volume, "error", 100),
        (Which::Wire, "lost", 1_000_000),
    ] {
        assert_eq!(waits(&samples(which, 3), which), [2, 0, 0, 0, 0]);
        for at in early {
            let text = changed(&samples(which, 3), at + 3, |line| {
                let [intended, _, end] = stamps(line);
                with_stamps(line, [intended, intended + 9, end])
            });
            assert_eq!(waits(&text, which), [9, 0, 0, 0, 0]);
        }
        for wait in [3, 1 << 32] {
            assert_eq!(waits(&delayed(which, wait, 100), which), [wait, 0, 0, 0, 0]);
            let text = changed(&delayed(which, wait, span), 3002, |line| {
                Some(line.replace("\"ok\"", &format!("\"{failed}\"")))
            });
            assert_eq!(waits(&text, which), [wait, 0, 0, 0, 0]);
        }
    }
}

/// A row of the volume ends at most 4,294,967,295 microseconds behind its start, the longest row the raw volume
/// case writes: an open row and a row of a rate part of that length are read, the open row with the two
/// microseconds it waited in its latency, and each is refused a microsecond longer. Line 4,911 is the row
/// behind the last part's 400.
#[test]
fn a_row_of_the_volume_lasts_no_longer_than_the_case_writes() {
    assert_eq!(SPAN_MAX_US, 4_294_967_295);
    let raw = read(Which::Volume, &delayed(Which::Volume, 2, SPAN_MAX_US)).unwrap();
    assert_eq!(raw.open().samples()[2999].latency_us(), SPAN_MAX_US + 2);
    let reason = "ends 4294967296 microseconds behind its start, and the volume's row lasts 4294967295 at most";
    let longer = delayed(Which::Volume, 2, SPAN_MAX_US + 1);
    assert_eq!(refusal(Which::Volume, &longer), (3002, reason.to_owned()));
    let end_us = 10_021_039 + SPAN_MAX_US + 1;
    let raw = read(Which::Volume, &drained(1, SPAN_MAX_US, end_us)).unwrap();
    assert_eq!(raw.rate(true).samples()[400].latency_us(), SPAN_MAX_US);
    let longer = drained(1, SPAN_MAX_US + 1, end_us);
    assert_eq!(refusal(Which::Volume, &longer), (4911, reason.to_owned()));
}

/// A row of the wire ends at most 4,294,967,295 microseconds behind its start as well, the longest row a raw
/// case's stamp holds: a lost open row and a lost row of a rate part of that length are read as lost, the open
/// row with the two microseconds it waited in its latency, and each is refused a microsecond longer, whatever
/// outcome it states. Line 4,811 is the row behind the last part's 800.
#[test]
fn a_row_of_the_wire_lasts_no_longer_than_a_case_writes() {
    let lost =
        |text: &str, at: usize| changed(text, at, |line| Some(line.replace("\"ok\"", "\"lost\"")));
    let longest = delayed(Which::Wire, 2, SPAN_MAX_US);
    let raw = read(Which::Wire, &lost(&longest, 3002)).unwrap();
    let last = raw.open().samples()[2999];
    assert_eq!((last.latency_us(), last.ok()), (SPAN_MAX_US + 2, false));
    let reason = "ends 4294967296 microseconds behind its start, and the wire's row lasts 4294967295 at most";
    let longer = delayed(Which::Wire, 2, SPAN_MAX_US + 1);
    for text in [lost(&longer, 3002), longer] {
        assert_eq!(refusal(Which::Wire, &text), (3002, reason.to_owned()));
    }
    let end_us = 10_021_039 + SPAN_MAX_US + 1;
    let longest = drained_of(Which::Wire, 1, SPAN_MAX_US, end_us);
    let raw = read(Which::Wire, &lost(&longest, 4811)).unwrap();
    let last = raw.rate(true).samples()[800];
    assert_eq!((last.latency_us(), last.ok()), (SPAN_MAX_US, false));
    let longer = drained_of(Which::Wire, 1, SPAN_MAX_US + 1, end_us);
    for text in [lost(&longer, 4811), longer] {
        assert_eq!(refusal(Which::Wire, &text), (4811, reason.to_owned()));
    }
}

/// A rate part starts a row on a turn that begins inside `saturation_s`, and a row's start is a later read of
/// the clock than its turn's first: the last part's rows of one turn at depth 4, started at the end of the
/// part's second and one, two and three microseconds behind it and ended behind the span, are read on the
/// volume and on the wire, each with the class of its section's row in the cycle.
#[test]
fn a_rate_part_reads_the_rows_its_last_turn_started_at_and_behind_its_span() {
    for (which, rows) in [(Which::Volume, 400), (Which::Wire, 800)] {
        let (names, [_, op]) = words(which);
        let name = names[4];
        let closing = closing_line(which, name, 10_021_040);
        let text = samples(which, 3);
        let whole = text.strip_suffix(closing.as_str());
        let mut text = whole.expect("the last part's closing line").to_owned();
        let load = taped(3).load;
        for k in 0..4 {
            let (start, class) = (10_021_040 + k as u64, load[(rows + k) % load.len()]);
            text.push_str(&format!(
                "[{start},{start},10021050,\"{op}\",{class},\"ok\"]\n"
            ));
        }
        text.push_str(&closing_line(which, name, 10_021_050));
        let raw = read(which, &text).unwrap();
        let part = raw.rate(true);
        assert_eq!(part.begin_us() + 1_000_000, 10_021_040);
        assert_eq!(part.samples().len(), rows + 4);
        let ends: Vec<u64> = part.samples()[rows..].iter().map(Sample::end_us).collect();
        assert_eq!(ends, [10_021_050; 4]);
    }
}

/// The fixture file of `which` and seed 3 with `late` as further rows of its last part, a part at depth 4 that
/// begins at 9,021,040 and whose span ends at 10,021,040: each is a start and an end, and the part closes at
/// the last of those ends.
fn drained_by(which: Which, late: &[(u64, u64)]) -> String {
    let rows = match which {
        Which::Volume => 400,
        Which::Wire => 800,
    };
    let (names, [_, op]) = words(which);
    let name = names[4];
    let closing = closing_line(which, name, 10_021_040);
    let text = samples(which, 3);
    let whole = text.strip_suffix(closing.as_str());
    let mut text = whole.expect("the last part's closing line").to_owned();
    let load = taped(3).load;
    for (k, (start, end)) in late.iter().enumerate() {
        let class = load[(rows + k) % load.len()];
        text.push_str(&format!(
            "[{start},{start},{end},\"{op}\",{class},\"ok\"]\n"
        ));
    }
    let end_us = late.iter().map(|(_, end)| *end).max().unwrap_or(10_021_040);
    text.push_str(&closing_line(which, name, end_us));
    text
}

/// A rate part holds at most its depth of rows that end at or behind its span, and starts no row behind the
/// earliest of those ends: a raw case starts a row only on a turn that begins inside `saturation_s` and reads
/// such an end only behind the part's last start. The four rows of the last turn of a part at depth 4, started
/// at and behind the span's end and ended together ten microseconds behind it, are read. A fifth row that
/// starts as they end, so that none is in flight at its start, is refused at its line: four rows end at or
/// behind the span, and it does too. A fifth row that starts a microsecond behind their end is refused as a
/// start behind such an end, and so is the second of two rows where the first ends behind the span and the
/// second starts behind that end, though the two rows are not in flight together. The end that bounds the
/// starts is the earliest of those ends and not the last one read: of three rows whose first two start in
/// the span's last microsecond and end five and nine microseconds behind the span, the third, started six
/// microseconds behind it, is refused at its line on both files. A reader that keeps the last such end takes
/// that start, reads the wire's file and refuses the volume's at the part's closing line alone, for its
/// three such rows. Two rows that start in the first one's last microsecond are read on the wire, whose
/// pinger may leave fewer than its depth in flight.
///
/// The volume's file is held from below as well where its last row starts at or behind the span's end: the raw
/// volume case's turn that starts a row leaves the depth in flight ahead of its one pick of completions. So
/// that tail of two rows, whose second starts five microseconds behind the span's end, is refused on the
/// volume at the part's closing line, and so are three of the batch's four rows, which all start at or behind
/// the span's end. Four rows of which the last starts in the first one's last microsecond are read: four rows
/// end at or behind the span. Two rows that start in the span's last microsecond and end behind it are read
/// on both: a part whose last row starts inside the span holds any count of such rows up to its depth.
///
/// The span's end itself counts on both sides of the rule. A row that ends exactly at the span's end is one
/// of the rows that end at or behind it, and a row that starts exactly there starts at or behind it: the tail
/// of two rows whose first ends at the span's end and whose second starts there is refused on the volume as a
/// part of two such rows, and read on the wire. The four rows that are read hold that first row and that
/// last one: the row that ends at the span's end is one of the four.
#[test]
fn a_rate_part_holds_its_depth_of_rows_that_end_at_or_behind_its_span() {
    const SPAN_END_US: u64 = 10_021_040;
    for (which, rows) in [(Which::Volume, 400), (Which::Wire, 800)] {
        let name = words(which).0[4];
        let first = match which {
            Which::Volume => 4511,
            Which::Wire => 4011,
        };
        let last = |late: &[(u64, u64)]| first + rows + late.len() - 1;
        let batch = [0, 1, 2, 3].map(|k| (SPAN_END_US + k, SPAN_END_US + 10));
        let raw = read(which, &drained_by(which, &batch)).unwrap();
        assert_eq!(raw.rate(true).samples().len(), rows + 4);
        let mut fifth = batch.to_vec();
        fifth.push((SPAN_END_US + 10, SPAN_END_US + 12));
        let counted = format!(
            "ends at or behind saturation_s with the 4 rows of the part {name} that end there"
        );
        assert_eq!(
            refusal(which, &drained_by(which, &fifth)),
            (last(&fifth), counted)
        );
        fifth[4] = (SPAN_END_US + 11, SPAN_END_US + 12);
        let behind = format!(
            "starts behind the end of a row of the part {name} that ended at or behind saturation_s"
        );
        assert_eq!(
            refusal(which, &drained_by(which, &fifth)),
            (last(&fifth), behind.clone())
        );
        let pair = [
            (SPAN_END_US - 1, SPAN_END_US + 5),
            (SPAN_END_US + 6, SPAN_END_US + 9),
        ];
        assert_eq!(
            refusal(which, &drained_by(which, &pair)),
            (last(&pair), behind.clone())
        );
        let tail = [
            (SPAN_END_US - 1, SPAN_END_US + 5),
            (SPAN_END_US - 1, SPAN_END_US + 9),
            (SPAN_END_US + 6, SPAN_END_US + 9),
        ];
        assert_eq!(
            refusal(which, &drained_by(which, &tail)),
            (last(&tail), behind)
        );
        let touching = [
            (SPAN_END_US - 1, SPAN_END_US + 5),
            (SPAN_END_US + 5, SPAN_END_US + 9),
        ];
        // The closing line stands behind the tail's last row.
        let short = |late: &[(u64, u64)]| {
            let held = late.len();
            let reason = format!(
                "closes the part {name} with {held} rows that end at or behind saturation_s, and behind a row that starts there the raw volume case holds the part's depth of 4 in flight"
            );
            (last(late) + 1, reason)
        };
        // A row that ends exactly at the span's end, and a row that starts exactly there.
        let at = [
            (SPAN_END_US - 1, SPAN_END_US),
            (SPAN_END_US, SPAN_END_US + 9),
        ];
        match which {
            Which::Volume => {
                assert_eq!(
                    refusal(which, &drained_by(which, &touching)),
                    short(&touching)
                );
                assert_eq!(
                    refusal(which, &drained_by(which, &batch[..3])),
                    short(&batch[..3])
                );
                assert_eq!(refusal(which, &drained_by(which, &at)), short(&at));
                let whole = [
                    at[0],
                    (SPAN_END_US - 1, SPAN_END_US + 9),
                    (SPAN_END_US - 1, SPAN_END_US + 9),
                    at[1],
                ];
                let raw = read(which, &drained_by(which, &whole)).unwrap();
                assert_eq!(raw.rate(true).samples().len(), rows + 4);
            }
            Which::Wire => {
                let raw = read(which, &drained_by(which, &touching)).unwrap();
                assert_eq!(raw.rate(true).samples().len(), rows + 2);
                let raw = read(which, &drained_by(which, &batch[..3])).unwrap();
                assert_eq!(raw.rate(true).samples().len(), rows + 3);
                let raw = read(which, &drained_by(which, &at)).unwrap();
                assert_eq!(raw.rate(true).samples().len(), rows + 2);
            }
        }
        let inside = [(SPAN_END_US - 1, SPAN_END_US + 5); 2];
        let raw = read(which, &drained_by(which, &inside)).unwrap();
        assert_eq!(raw.rate(true).samples().len(), rows + 2);
    }
}

/// An accepted file keeps its header as the file holds it: a header with a space behind an interior comma, which
/// a JSON value may hold, is read and given back byte for byte, apart from the fixture's own header.
#[test]
fn an_accepted_file_keeps_its_header_as_the_file_holds_it() {
    for which in [Which::Volume, Which::Wire] {
        let text = samples(which, 3);
        let spaced = changed(&text, 1, |line| {
            Some(line.replacen(",\"kind\"", ", \"kind\"", 1))
        });
        let raw = read(which, &spaced).unwrap();
        assert_eq!(raw.header(), line(&spaced, 1));
        assert_ne!(raw.header(), line(&text, 1));
    }
}

/// A row of the wire is `ok` where it ends less than a second behind its start and `lost` from a second on, the
/// wire case's rule of a lost exchange: each outcome is read on its side of the second and refused on the other
/// side, and a row found lost seven microseconds behind the second is read as lost and refused as `ok`, for a
/// hit and a fill of the open part, for a hit of a rate part, the last of its 500 rows at line
/// 3,756 with the lines behind it moved on, and for a fill of a rate part, the row behind the last part's 800 at
/// line 4,811.
#[test]
fn a_row_of_the_wire_is_ok_inside_its_second_and_lost_from_it_on() {
    assert_eq!(LOST_US, 1_000_000);
    let sides = |lasting: &dyn Fn(u64, &str) -> Result<bool, Refused>, at: usize| {
        let refused = |reason: &str| Refused {
            line: at,
            reason: reason.to_owned(),
        };
        assert_eq!(lasting(999_999, "ok"), Ok(true), "line {at}");
        assert_eq!(lasting(1_000_000, "lost"), Ok(false), "line {at}");
        assert_eq!(lasting(1_000_007, "lost"), Ok(false), "line {at}");
        let late = "holds the outcome \"ok\" 1000000 microseconds behind its start, where the wire's row is \"lost\"";
        assert_eq!(lasting(1_000_000, "ok"), Err(refused(late)));
        let later = "holds the outcome \"ok\" 1000007 microseconds behind its start, where the wire's row is \"lost\"";
        assert_eq!(lasting(1_000_007, "ok"), Err(refused(later)));
        let early = "holds the outcome \"lost\" 999999 microseconds behind its start, where the wire's row is \"ok\"";
        assert_eq!(lasting(999_999, "lost"), Err(refused(early)));
    };
    let outcome = |line: &str, outcome: &str| line.replace("\"ok\"", &format!("\"{outcome}\""));
    let text = samples(Which::Wire, 3);
    let fill = 1 + text
        .lines()
        .position(|line| line.contains("\"fill\""))
        .unwrap();
    assert!(line(&text, 3).contains("\"hit\"") && fill < 3003);
    for at in [3, fill] {
        let [intended, start, _] = stamps(line(&text, at));
        let lasting = |span: u64, word: &str| {
            let text = changed(&text, at, |line| {
                with_stamps(&outcome(line, word), [intended, start, start + span])
            });
            let read = read(Which::Wire, &text);
            read.map(|raw| raw.open().samples()[at - 3].ok())
        };
        sides(&lasting, at);
    }
    let moved = shifted(&text, 3757, 1 << 21);
    assert!(line(&moved, 3756).contains("\"hit\"") && line(&moved, 3757).contains("\"end_us\""));
    let start = stamps(line(&moved, 3756))[1];
    let lasting = |span: u64, word: &str| {
        let text = changed(&moved, 3756, |line| {
            with_stamps(&outcome(line, word), [start, start, start + span])
        });
        let read = read(Which::Wire, &text);
        read.map(|raw| raw.rate(false).samples()[499].ok())
    };
    sides(&lasting, 3756);
    let lasting = |span: u64, word: &str| {
        let text = drained_of(Which::Wire, 1, span, 10_021_039 + span);
        let text = changed(&text, 4811, |line| Some(outcome(line, word)));
        let read = read(Which::Wire, &text);
        read.map(|raw| raw.rate(true).samples()[800].ok())
    };
    sides(&lasting, 4811);
}

/// The reader opens the headers the two raw cases' own fixtures hold for the small workload and its seed 1,
/// literal for literal but for the two patch sets, which a raw case's fixture takes from its build and this
/// case from [`PATCHED`]: the volume's at a transfer that takes the large object whole and at half of it, and
/// the wire's. It refuses each of them where the digest is that of the small plan with its objects at a
/// payload's edge, 16,336, 8,145, 241,011 and 8,192 bytes, which give the same datagrams and commands: the
/// header a case writes where it ran by that plan under the small workload's tape.
#[test]
fn the_reader_opens_the_headers_the_raw_cases_fixtures_hold() {
    let small = Workload::read(SMALL.as_bytes()).unwrap();
    let members = r#""kind":"io2-served","seed":1,"workload_sha256":"af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8""#;
    let planned =
        r#""plan_sha256":"e2771978a7d91a5909b8013f2eeda99e77858f5bd1736a5f5c7d5076721886b5""#;
    let edged =
        r#""plan_sha256":"0496985ecac84e6a8d52b2ab81e83721624c3151e74a03b63500f0c00aeefbd1""#;
    let small_plan = "object_bytes 8192 15743 241011 8076
metadata_bytes 48 48 48 0
population_objects 4
volume_gib 1
concurrency 2
steady_s 1
saturation_s 1
raw_flush false
";
    let edged_plan = small_plan.replace("8192 15743 241011 8076", "16336 8145 241011 8192");
    for (plan, member) in [(small_plan, planned), (edged_plan.as_str(), edged)] {
        let digest = sha256::hex(plan.as_bytes());
        assert_eq!(format!("\"plan_sha256\":\"{digest}\""), member);
    }
    let taped =
        r#""tape_sha256":"f97fa1e13ce1cb544b0c9b17ad03fc85a3e875b998031a300ef51b4e0448a32a""#;
    let written = tape_sha256(&small, 1);
    assert_eq!(format!("\"tape_sha256\":\"{written}\""), taped);
    assert_eq!(Schedule::of(&small, 1).unwrap().tape_sha256(), written);
    let volume = |transfer: u64, large: u64| {
        format!(
            "{{\"raw\":\"volume\",{members},\"built_from\":\"{COMMIT}\",\"facts\":{{\"sector_bytes\":512,\"transfer_bytes\":{transfer},\"large_commands\":{large},{PATCHED},{planned},{taped}}}}}\n"
        )
    };
    let wire = format!(
        "{{\"raw\":\"wire\",{members},\"built_from\":\"{COMMIT}\",\"facts\":{{\"data_datagrams\":[2,2,30,1],{PATCHED},{planned},{taped}}}}}\n"
    );
    for (which, header) in [
        (Which::Volume, volume(262_144, 1)),
        (Which::Volume, volume(131_072, 2)),
        (Which::Wire, wire),
    ] {
        let opened = Opened::open(which, header.as_bytes(), &small);
        let opened = opened.unwrap_or_else(|refused| panic!("{header}: {refused}"));
        assert_eq!((opened.seed(), opened.commit()), (1, COMMIT));
        let stale = header.replace(planned, edged);
        let refused = Opened::open(which, stale.as_bytes(), &small).err();
        let refused = refused.expect("the header of the plan at a payload's edge is refused");
        assert_eq!(
            (refused.line, refused.reason.as_str()),
            (1, "was run by another plan than the workload's")
        );
    }
}

/// The source of the raw volume case, which declares limits the reader states again.
const RAW_VOLUME: &str =
    include_str!("../../../../kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs");
/// The source of the raw wire case, which declares limits the reader states again.
const RAW_WIRE: &str = include_str!("../../../../kestrike/src/net/host_pair_tests/raw_wire.rs");
/// The source of the transport's geometry, which declares the fragment a DATA datagram of the wire carries.
const GEOMETRY: &str = include_str!("../../../../kestrike/src/net/geometry.rs");

/// Each limit the reader states again is the one its raw case declares: the declaration stands once in the
/// case's file, as a whole line outside comments and literals, and states the number the reader's constant
/// holds. A row's commands and a row's span are held to the widths of the fields a case's stamp counts them
/// in, and `PLAN` of both cases holds the names of [`NAMES`] in their order. So a limit that changes in a case
/// alone, or in the reader alone, fails here and not as a file refused behind a run on the pair. The suffix
/// under which `lines` refuses a samples path, [`PENDING`], is held the same way: each case declares it once,
/// as the suffix of its samples file's second name. So are the two patch sets of a header: each case formats
/// them by one line under the names and in the order of the fixture headers' [`PATCHED`], so a member renamed
/// or moved in a case alone fails here.
#[test]
fn the_reader_s_limits_are_the_raw_cases_declared_limits() {
    let views = [code(RAW_VOLUME), code(RAW_WIRE), code(GEOMETRY)];
    let volume = (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs",
        views[0].as_str(),
    );
    let wire = (
        "crates/kestrike/src/net/host_pair_tests/raw_wire.rs",
        views[1].as_str(),
    );
    let geometry = ("crates/kestrike/src/net/geometry.rs", views[2].as_str());
    for ((file, view), declaration, stated, held) in [
        (volume, "const UNIT: u64 = 4096;", 4096, UNIT_BYTES),
        (volume, "const SPAN_GIB_MAX: u64 = 95;", 95, SPAN_GIB_MAX),
        (
            volume,
            "const BUFFER: u32 = 256 << 10;",
            256 << 10,
            COMMAND_MAX_BYTES,
        ),
        (volume, "const QUEUE: u32 = 64;", 64, QUEUE),
        (
            volume,
            "const QUEUE_PER_OBJECT: u32 = 4;",
            4,
            QUEUE_PER_OBJECT,
        ),
        (
            volume,
            "const PART_ROWS_MAX: usize = 1 << 25;",
            1 << 25,
            COUNT_MAX,
        ),
        (volume, "left: u8,", u64::from(u8::MAX), COMMANDS_MAX),
        (volume, "span_us: u32,", u64::from(u32::MAX), SPAN_MAX_US),
        (
            volume,
            "const ROWS_PER_SECOND: u64 = 300_000;",
            300_000,
            ROWS_PER_SECOND,
        ),
        (
            volume,
            "const PAGE_BOUND_US: u64 = 1_000_000;",
            1_000_000,
            PAGE_BOUND_US,
        ),
        (
            wire,
            "const ROWS_PER_SECOND: u64 = 300_000;",
            300_000,
            ROWS_PER_SECOND,
        ),
        (wire, "const SLOTS: u32 = 1024;", 1024, SLOTS),
        (wire, "const LOST_US: u64 = 1_000_000;", 1_000_000, LOST_US),
        (wire, "const STRIPE: u32 = 64;", 64, STRIPE_DATAGRAMS),
        (wire, "const COUNTERS: usize = 5;", 5, COUNTERS as u64),
        (wire, "const PART_ROWS: u64 = 1 << 25;", 1 << 25, COUNT_MAX),
        (wire, "span_us: u32,", u64::from(u32::MAX), SPAN_MAX_US),
        (
            wire,
            "const DATA_LEN: u32 = FRAGMENT_LEN;",
            8192,
            DATA_BYTES,
        ),
        (
            wire,
            "use crate::net::geometry::FRAGMENT_LEN;",
            8192,
            DATA_BYTES,
        ),
        (
            geometry,
            "pub const FRAGMENT_LEN: u32 = 8192;",
            8192,
            DATA_BYTES,
        ),
    ] {
        assert_eq!(
            view.lines()
                .filter(|line| line.trim() == declaration)
                .count(),
            1,
            "{file} holds the line `{declaration}` once outside comments and literals"
        );
        assert_eq!(held, stated, "the reader's copy of `{declaration}`");
    }
    // The rows a case stores of a part and the refusal of a rate part that filled them, which the reader's
    // `storage` and its bound on a rate part state again: each line of the cases' rule once.
    for ((file, view), line) in [
        (volume, ".saturating_mul(ROWS_PER_SECOND)"),
        (volume, ".min(PART_ROWS_MAX as u64);"),
        (volume, "(rate as usize).max(open).max(queue as usize)"),
        (
            volume,
            "let rows = reserved(part_rows(tape.open.len(), plan.saturation_s, depth))?;",
        ),
        (volume, "let limit = rows.capacity().min(PART_ROWS_MAX);"),
        (volume, "self.rows.len() >= self.limit"),
        (volume, "if rig.full() {"),
        (
            wire,
            "let rate_rows = saturation_s.saturating_mul(ROWS_PER_SECOND).min(PART_ROWS);",
        ),
        (wire, "Ok(rate_rows.max(open) as usize)"),
        (
            wire,
            "let rows = part_rows(plan.saturation_s, tape.open.len())?;",
        ),
        (wire, "rows.min(PART_ROWS as usize)"),
        (wire, "if pinger.rows.len() >= pinger.room {"),
    ] {
        assert_eq!(
            view.lines().filter(|held| held.trim() == line).count(),
            1,
            "{file} holds the line `{line}` once outside comments and literals"
        );
    }
    let names: String = NAMES
        .iter()
        .map(|name| format!("    \"{name}\",\n"))
        .collect();
    let plan = format!("const PLAN: [&str; {}] = [\n{names}];\n", NAMES.len());
    let suffix = format!("\nconst PENDING: &str = \"{PENDING}\";\n");
    // The two patch sets of a header: each case formats them by one line, under the names and in the order
    // of the fixture headers.
    let members =
        r#"format!("\"install_patches\":{installed},\"commit_patches\":\"{committed}\"")"#;
    let fixture = format!("\"install_patches\":\"{PATCHES}\",\"commit_patches\":\"{PATCHES}\"");
    assert_eq!(PATCHED, fixture, "the fixture headers' two members");
    for (file, source) in [(volume.0, RAW_VOLUME), (wire.0, RAW_WIRE)] {
        let kept = code_text(source, Path::new(file)).expect("each comment closes");
        assert_eq!(
            kept.matches(members).count(),
            1,
            "{file} holds `{members}` once"
        );
        assert_eq!(
            kept.matches(&plan).count(),
            1,
            "{file} holds `PLAN` once, with the names of the plan's lines in the tool's order"
        );
        assert_eq!(
            kept.matches(&suffix).count(),
            1,
            "{file} declares the suffix of its samples file's second name once, the one `lines` refuses"
        );
    }
}

/// The source of the native port, which declares the allowance counters its read gives and their order.
const PORT: &str = include_str!("../../../../kestrike/src/native/ena.rs");

/// The reader's names of a port's counters are the names the native port declares for its read, in the port's
/// order, which is the order a raw wire case writes a port's counts in: the regime's rule reads the inbound
/// bandwidth count at the first place and the outbound at the second.
#[test]
fn the_reader_names_a_port_s_counters_in_the_order_of_the_port_s_read() {
    let names: String = COUNTER_NAMES
        .iter()
        .map(|name| format!("    c\"{name}\",\n"))
        .collect();
    let read = format!("pub const ALLOWANCES: [&CStr; {COUNTERS}] = [\n{names}];\n");
    let port = "crates/kestrike/src/native/ena.rs";
    let kept = code_text(PORT, Path::new(port)).expect("each comment closes");
    assert_eq!(
        kept.matches(&read).count(),
        1,
        "{port} declares the counters of the port's read once, in the reader's order"
    );
}

/// The source of the raw wire case's cases, which hold the two lines of a rate part as the case writes them.
const RAW_WIRE_CASES: &str =
    include_str!("../../../../kestrike/src/net/host_pair_tests/raw_wire_tests.rs");

/// The two lines of a rate part that the raw wire case's row writer is held to, byte for byte, by its own
/// case are lines the reader takes for a rate part of the wire: its opening line and its closing line, each
/// with its stamps and the member behind them. So a form that changes in the writer alone, or in the reader
/// alone, fails here and not as a file refused behind a run on the pair. The same lines with the member cut
/// off are refused for it.
#[test]
fn the_wire_case_s_written_lines_of_a_rate_part_are_lines_the_reader_takes() {
    let written = |head: &str| {
        let mut lines = RAW_WIRE_CASES.lines().filter(|line| line.starts_with(head));
        let line = lines.next().expect("the wire's cases hold the line");
        assert!(
            lines.next().is_none(),
            "the wire's cases hold `{head}` once"
        );
        line
    };
    let lacks =
        "holds no counters of the two ports, which each line of a rate part of the wire holds";
    let opening = written("{\"part\":\"hit\",\"depth\":2,\"begin_us\":1126060,\"counters\":");
    let closing = written("{\"part\":\"hit\",\"end_us\":1126300,\"counters\":");
    let whole = |line: &str| parse(line.as_bytes()).expect("the line is one JSON value");
    let cut = |line: &str| {
        let bare = line.split_once(",\"counters\"").expect("the member").0;
        parse(format!("{bare}}}").as_bytes()).expect("the line without its member")
    };
    let opened = ["part", "depth", "begin_us"];
    assert!(matches!(
        bounded(&whole(opening), "hit", opened, true),
        Ok(Some(_))
    ));
    assert_eq!(
        bounded(&cut(opening), "hit", opened, true).err(),
        Some(lacks)
    );
    let closed = ["part", "end_us"];
    assert!(matches!(
        bounded(&whole(closing), "hit", closed, true),
        Ok(Some(_))
    ));
    assert_eq!(
        bounded(&cut(closing), "hit", closed, true).err(),
        Some(lacks)
    );
}

/// A line of a rate part of the wire that names another part is no line of the part, whatever it holds behind
/// the name: the opening line and the closing line of `hit-1`, each made to name `fill`, are refused in the
/// part's own words, with the member, with a member out of form and in the stamps' form alone. The member's
/// faults are for a line that
/// names the part: the same two lines under their own name and without the member are refused for it.
#[test]
fn a_line_of_a_rate_part_that_names_another_part_is_refused_as_no_line_of_the_part() {
    let text = samples(Which::Wire, 3);
    let renamed = |line: &str| {
        let named = line.replace("\"part\":\"hit-1\"", "\"part\":\"fill\"");
        assert_ne!(named, line, "the line names the part hit-1");
        named
    };
    let bare = |line: &str| {
        let stamps = line.replace(bound(Which::Wire), "");
        assert_ne!(stamps, line, "the line holds the member");
        stamps
    };
    let lacks =
        "holds no counters of the two ports, which each line of a rate part of the wire holds";
    for (at, own, line) in [
        (3004, "does not open the part hit-1", "opening"),
        (
            3255,
            "is no row and no closing line of the part hit-1",
            "closing",
        ),
    ] {
        let other = (at, own.to_owned());
        let with_member = changed(&text, at, |held| Some(renamed(held)));
        assert_eq!(refusal(Which::Wire, &with_member), other, "{line}");
        let out_of_form = changed(&text, at, |held| {
            let four = r#","counters":{"client":[0,0,0,0],"owner":null}"#;
            let formed = held.replace(bound(Which::Wire), four);
            assert_ne!(formed, held, "the line holds the member");
            Some(renamed(&formed))
        });
        assert_eq!(refusal(Which::Wire, &out_of_form), other, "{line}");
        let stamps_alone = changed(&text, at, |held| Some(bare(&renamed(held))));
        assert_eq!(refusal(Which::Wire, &stamps_alone), other, "{line}");
        let named = changed(&text, at, |held| Some(bare(held)));
        let fault = format!("{lacks}: the {line} line of the part hit-1");
        assert_eq!(refusal(Which::Wire, &named), (at, fault));
    }
}

/// Each line of a rate part of the wire's file holds both ports' counters behind its stamp, and the reader
/// keeps them: each port's five counts, the greatest count whole, or `None` for a port the line holds
/// `null` for, also where the line holds `null` for both. `Part::counters` gives the snapshot of the opening
/// line ahead of the closing line's, and
/// `None` for the wire's open part and for every part of the volume's file. The fixture's wire file holds
/// the part `hit-1` from line 3,004 to line 3,255.
/// A rate part whose opening line or closing line lacks the member is refused at that line; so is a member
/// of another form, under `client` or under `owner`, a member under another name in its place, and a line
/// of the open part or of the volume's file that holds one.
#[test]
fn a_rate_part_of_the_wire_holds_both_ports_counters_and_is_refused_without_them() {
    let text = samples(Which::Wire, 3);
    assert_eq!(COUNTERS, 5);
    let still = Snapshot {
        client: Some([0; COUNTERS]),
        owner: Some([0; COUNTERS]),
    };
    let raw = read(Which::Wire, &text).unwrap();
    let held: Vec<_> = raw.parts().iter().map(Part::counters).collect();
    let bounds = Some(&[still; 2]);
    assert_eq!(held, [None, bounds, bounds, bounds, bounds]);
    let volume = read(Which::Volume, &samples(Which::Volume, 3)).unwrap();
    assert!(volume.parts().iter().all(|part| part.counters().is_none()));
    let with = |text: &str, at: usize, counters: &str| {
        changed(text, at, |line| {
            Some(line.replace(bound(Which::Wire), counters))
        })
    };
    let ahead = r#","counters":{"client":[1,2,3,4,18446744073709551615],"owner":null}"#;
    let behind = r#","counters":{"client":null,"owner":[5,6,7,8,9]}"#;
    let read_back = read(Which::Wire, &with(&with(&text, 3004, ahead), 3255, behind)).unwrap();
    assert_eq!(
        read_back.parts()[1].samples().len(),
        raw.parts()[1].samples().len()
    );
    let expected = [
        Snapshot {
            client: Some([1, 2, 3, 4, u64::MAX]),
            owner: None,
        },
        Snapshot {
            client: None,
            owner: Some([5, 6, 7, 8, 9]),
        },
    ];
    assert_eq!(read_back.parts()[1].counters(), Some(&expected));
    assert_eq!(read_back.parts()[2].counters(), bounds);
    // A line that holds `null` for both ports is taken: neither port gave counts at that bound.
    let neither = r#","counters":{"client":null,"owner":null}"#;
    let unread = read(Which::Wire, &with(&text, 3255, neither)).unwrap();
    let none = Snapshot {
        client: None,
        owner: None,
    };
    assert_eq!(unread.parts()[1].counters(), Some(&[still, none]));
    let lacks =
        "holds no counters of the two ports, which each line of a rate part of the wire holds";
    for (at, line) in [(3004, "opening"), (3255, "closing")] {
        let refused = refusal(Which::Wire, &with(&text, at, ""));
        let reason = format!("{lacks}: the {line} line of the part hit-1");
        assert_eq!(refused, (at, reason));
    }
    let formed = "holds counters that are not each port's five counts or null";
    for counters in [
        r#","counters":{"client":[0,0,0,0],"owner":null}"#,
        r#","counters":{"client":[0,0,0,0,0,0],"owner":null}"#,
        r#","counters":{"client":[0,0,0,0,"0"],"owner":null}"#,
        r#","counters":{"client":[0,0,0,0,-1],"owner":null}"#,
        r#","counters":{"client":0,"owner":null}"#,
        r#","counters":{"client":null,"owner":[0,0,0,0]}"#,
        r#","counters":{"client":null}"#,
        r#","counters":{"owner":null,"client":null}"#,
        r#","counters":{"client":null,"owner":null,"missed":0}"#,
        r#","counters":null"#,
    ] {
        for (at, line) in [(3004, "opening"), (3255, "closing")] {
            let refused = refusal(Which::Wire, &with(&text, at, counters));
            let reason = format!("{formed}: the {line} line of the part hit-1");
            assert_eq!(refused, (at, reason), "{counters}");
        }
    }
    // The member stands behind the stamp of a rate part's line of the wire, and on no other line.
    let ahead_of_stamp = changed(&text, 3004, |line| {
        let (held, stamp, behind) = stamped(line);
        let (held, begin) = held.rsplit_once(',').expect("the stamp's name");
        let counters = behind.strip_suffix('}').expect("a line's closing brace");
        Some(format!("{held}{counters},{begin}:{stamp}}}"))
    });
    let opens = (3004, "does not open the part hit-1".to_owned());
    assert_eq!(refusal(Which::Wire, &ahead_of_stamp), opens);
    // A member in its form under another name is no line of the part.
    let named = bound(Which::Wire).replace("counters", "counts");
    assert_eq!(refusal(Which::Wire, &with(&text, 3004, &named)), opens);
    let closes = "is no row and no closing line of the part hit-1".to_owned();
    let renamed = refusal(Which::Wire, &with(&text, 3255, &named));
    assert_eq!(renamed, (3255, closes));
    let suffixed = |text: &str, at: usize| {
        changed(text, at, |line| {
            let line = line.strip_suffix('}').expect("a part's line");
            Some(format!("{line}{}}}", bound(Which::Wire)))
        })
    };
    let open = (2, "does not open the part open".to_owned());
    assert_eq!(refusal(Which::Wire, &suffixed(&text, 2)), open);
    let closes = "is no row and no closing line of the part open".to_owned();
    assert_eq!(refusal(Which::Wire, &suffixed(&text, 3003)), (3003, closes));
    let device = suffixed(&samples(Which::Volume, 3), 3004);
    let opens = (3004, "does not open the part read-1".to_owned());
    assert_eq!(refusal(Which::Volume, &device), opens);
}

/// No volume's file is one of a workload that asks for a flush, whose plan the raw volume case refuses: the
/// header of such a workload is refused on the volume, and the wire's file of it, whose case keeps no flush, is
/// read whole. Each header names the flushed workload's digest and the digests of its plan and of its tape, as
/// a case that ran by them writes it.
#[test]
fn a_volume_s_file_of_a_workload_that_asks_for_a_flush_is_refused() {
    let text = WORKLOAD.replace("\"raw_flush\":false", "\"raw_flush\":true");
    let flushed = Workload::read(text.as_bytes()).unwrap();
    let plan = plan_text(4, 1);
    let asked = plan.replace("raw_flush false", "raw_flush true");
    let header = |which: Which| {
        line(&samples(which, 3), 1)
            .replace(workload().sha256(), flushed.sha256())
            .replace(
                &sha256::hex(plan.as_bytes()),
                &sha256::hex(asked.as_bytes()),
            )
            .replace(&tape_sha256(&workload(), 3), &tape_sha256(&flushed, 3))
    };
    let volume = format!("{}\n", header(Which::Volume));
    let refused = Opened::open(Which::Volume, volume.as_bytes(), &flushed).err();
    let refused = refused.expect("the volume's header is refused");
    let reason = "belongs to a workload that asks for a flush, which the raw volume case refuses";
    assert_eq!((refused.line, refused.reason.as_str()), (1, reason));
    let wire = changed(&samples(Which::Wire, 3), 1, |_| Some(header(Which::Wire)));
    assert_ne!(line(&wire, 1), line(&samples(Which::Wire, 3), 1));
    let read = read_for(Which::Wire, &wire, &flushed);
    assert!(read.is_ok(), "the wire's file is read whole: {read:?}");
}

/// No file is one of a workload with an object longer than its raw case takes. On the wire an object of 64
/// DATA datagrams, 524,288 bytes with its metadata, opens, and one of a byte more, 65 datagrams, is refused
/// under a header that states 65; the volume's header of that workload opens. On the volume a row counts 255
/// commands: an object of 256 commands, 1,044,481 bytes at a transfer of 4,096, is refused by that count under
/// a header that states 256, and opens at the transfer of 256 KiB, where it takes four. An object of 255
/// commands passes the count, and the queue the raw volume case asks for refuses it: at no concurrency does
/// that queue hold an object of more than 64 commands. Each header names its workload's digest and its plan's.
#[test]
fn a_file_of_an_object_longer_than_its_raw_case_takes_is_refused() {
    assert_eq!((STRIPE_DATAGRAMS, COMMANDS_MAX), (64, 255));
    let opened = sized;
    let stripe = 64 * 8192 - 48;
    let counts = |large: u64| format!("\"data_datagrams\":[2,2,{large},1]");
    assert_eq!(opened(Which::Wire, stripe, &counts(64)), Ok(()));
    let longer = "line 1: belongs to a workload with an object of 65 DATA datagrams, more than the 64 of a stripe of the raw wire case";
    assert_eq!(
        opened(Which::Wire, stripe + 1, &counts(65)),
        Err(longer.to_owned())
    );
    let geometry = |transfer: u64, commands: u64| {
        format!("\"sector_bytes\":512,\"transfer_bytes\":{transfer},\"large_commands\":{commands}")
    };
    assert_eq!(
        opened(Which::Volume, stripe + 1, &geometry(262_144, 3)),
        Ok(()),
        "the stripe is the wire's alone"
    );
    let most = 255 * 4096 - 48;
    let queued = "line 1: gives 4 objects of the longest class 1020 commands, more than the 64 the raw volume case asks its driver to hold";
    assert_eq!(
        opened(Which::Volume, most, &geometry(4096, 255)),
        Err(queued.to_owned()),
        "255 commands pass the row's count"
    );
    let more = "line 1: gives the longest object 256 commands, more than the 255 a row of the raw volume case counts";
    assert_eq!(
        opened(Which::Volume, most + 1, &geometry(4096, 256)),
        Err(more.to_owned())
    );
    assert_eq!(
        opened(Which::Volume, most + 1, &geometry(262_144, 4)),
        Ok(()),
        "the count is of the commands at the stated transfer"
    );
}

/// No volume's file is one of a workload whose `concurrency` objects of the longest class take more commands
/// than the queue the raw volume case asks its driver for, four commands for each object of the concurrency
/// and 64 at least: the driver grants that queue or a shorter one, and the case refuses a plan whose objects
/// in flight take more. At each concurrency the header of the longest object that fills the queue opens, and
/// the header of an object of a byte more, one command more at a transfer of 4,096 bytes, is refused: 64 and
/// 65 commands at a concurrency of 1, 16 and 17 at 4, 4 and 5 at 16, at 17 and at 1,024, where the queues hold
/// 64, 64, 64, 68 and 4,096 commands. The wire's header of a refused workload opens: the queue is the
/// volume's alone. The fixture's own object, 59 commands at a transfer of 4,096 bytes, is refused at the
/// fixture's concurrency of 4 and opens at a transfer of 16,384 bytes, where it takes 15. Each header states
/// the commands the sizes give and names its workload's digest and its plan's.
#[test]
fn a_volume_s_file_of_more_commands_than_the_case_s_queue_holds_is_refused() {
    let geometry = |transfer: u64, commands: u64| {
        format!("\"sector_bytes\":512,\"transfer_bytes\":{transfer},\"large_commands\":{commands}")
    };
    for (concurrency, commands) in [(1, 64), (4, 16), (16, 4), (17, 4), (1024, 4)] {
        let held = queue(concurrency);
        assert_eq!(concurrency * commands, held, "the objects fill the queue");
        let fills = commands * 4096 - 48;
        assert_eq!(
            sized_at(Which::Volume, concurrency, fills, &geometry(4096, commands)),
            Ok(()),
            "{concurrency} objects of {commands} commands"
        );
        let above = commands + 1;
        let needed = concurrency * above;
        let reason = format!(
            "line 1: gives {concurrency} objects of the longest class {needed} commands, more than the {held} the raw volume case asks its driver to hold"
        );
        assert_eq!(
            sized_at(
                Which::Volume,
                concurrency,
                fills + 1,
                &geometry(4096, above)
            ),
            Err(reason)
        );
        let wire = format!("\"data_datagrams\":[2,2,{},1]", (fills + 49).div_ceil(8192));
        assert_eq!(
            sized_at(Which::Wire, concurrency, fills + 1, &wire),
            Ok(()),
            "the queue is the volume's alone"
        );
    }
    let reason = "line 1: gives 4 objects of the longest class 236 commands, more than the 64 the raw volume case asks its driver to hold";
    assert_eq!(
        sized(Which::Volume, 241_011, &geometry(4096, 59)),
        Err(reason.to_owned())
    );
    assert_eq!(sized(Which::Volume, 241_011, &geometry(16_384, 15)), Ok(()));
}

/// No volume's file is one of a workload whose span is above 95 GiB, which the raw volume case refuses ahead
/// of its prefill: the volume's header of the fixture workload with a span of 95 GiB opens, and with a span of
/// 96 GiB it is refused, while the wire's header of that workload opens, since the span is the volume's alone.
/// Each header names its workload's digest and the digests of its plan and of its tape, as a case that ran by
/// them writes it.
#[test]
fn a_volume_s_file_of_a_span_above_the_case_s_is_refused() {
    assert_eq!(SPAN_GIB_MAX, 95);
    let opened = |which: Which, gib: u64| {
        let text = WORKLOAD.replace("\"volume_gib\":1", &format!("\"volume_gib\":{gib}"));
        let spanned = Workload::read(text.as_bytes()).expect("the workload reads");
        let plan = plan_text(4, 1);
        let asked = plan.replace("volume_gib 1\n", &format!("volume_gib {gib}\n"));
        assert_ne!(asked, plan, "the plan of the other span");
        let header = line(&samples(which, 3), 1)
            .replace(workload().sha256(), spanned.sha256())
            .replace(
                &sha256::hex(plan.as_bytes()),
                &sha256::hex(asked.as_bytes()),
            )
            .replace(&tape_sha256(&workload(), 3), &tape_sha256(&spanned, 3));
        let header = format!("{header}\n");
        let opened = Opened::open(which, header.as_bytes(), &spanned);
        opened.map(|_| ()).map_err(|refused| refused.to_string())
    };
    assert_eq!(opened(Which::Volume, 95), Ok(()));
    let reason = "line 1: belongs to a workload with a span of 96 GiB, more than the 95 GiB the raw volume case prefills";
    assert_eq!(opened(Which::Volume, 96), Err(reason.to_owned()));
    assert_eq!(
        opened(Which::Wire, 96),
        Ok(()),
        "the span is the volume's alone"
    );
}

/// A file names the plan its case ran by in its header's `facts`, ahead of the tape's digest, their last member:
/// the SHA-256 of the plan file's bytes.
/// The fixture file, whose digest is that of the plan the tool prints for the workload, is read.
/// A file that was run by another plan is refused at line 1: a plan of other sizes that give the same datagrams
/// and commands, and a plan of another span of the volume. A member that is no digest of 64 lowercase
/// hexadecimal digits, the workload's own in capitals among them, names no plan's digest. A header that lacks
/// the member, or holds it in another place, holds other facts.
#[test]
fn a_file_that_was_run_by_another_plan_is_refused_at_its_header() {
    let printed = "1da593d531c000154582eb17dae6c0603518126dbeeea5de3fb220375356f2a4";
    let plan = plan_text(4, 1);
    assert_eq!(sha256::hex(plan.as_bytes()), printed);
    assert_eq!(
        crate::tools::measure_raw_pair::plan::text(&workload()),
        plan,
        "the fixture's plan file is the plan the tool prints for the fixture workload"
    );
    let edged = plan.replace("8192 15743 241011 8076", "16336 8145 241011 8192");
    let edged = sha256::hex(edged.as_bytes());
    assert_eq!(
        edged,
        "4373ea69d75af7c371319aef6d8b285a87c32b09c31f5f74e4c66395ddb3f29d"
    );
    let wider = sha256::hex(plan.replace("volume_gib 1", "volume_gib 2").as_bytes());
    let other = "was run by another plan than the workload's";
    for which in [Which::Volume, Which::Wire] {
        let facts = other_facts(which);
        let text = samples(which, 3);
        let member = format!("\"plan_sha256\":\"{printed}\"");
        assert!(
            line(&text, 1).contains(&format!(",{member},\"tape_sha256\":\"")),
            "the member stands ahead of the tape's digest, the last of the facts"
        );
        assert!(read(which, &text).is_ok(), "the workload's own plan");
        let with = |from: &str, to: &str| {
            assert!(line(&text, 1).contains(from), "{from}");
            refusal(
                which,
                &changed(&text, 1, |line| Some(line.replacen(from, to, 1))),
            )
        };
        for digest in [&edged, &wider] {
            let named = format!("\"plan_sha256\":\"{digest}\"");
            assert_eq!(with(&member, &named), (1, other.to_owned()), "{digest}");
        }
        let formless = "names no plan digest of 64 lowercase hexadecimal digits";
        for stated in [
            format!("\"{}\"", printed.to_uppercase()),
            format!("\"{}\"", &printed[1..]),
            "7".to_owned(),
        ] {
            let named = format!("\"plan_sha256\":{stated}");
            let refused = with(&member, &named);
            assert_eq!(refused, (1, formless.to_owned()), "{stated}");
        }
        assert_eq!(with(&format!(",{member}"), ""), (1, facts.clone()));
        let first = changed(&text, 1, |line| {
            let line = line.replacen(&format!(",{member}"), "", 1);
            Some(line.replacen("\"facts\":{", &format!("\"facts\":{{{member},"), 1))
        });
        assert_eq!(refusal(which, &first), (1, facts));
    }
}

/// A file names the tape its case read, as the last member of its header's `facts`: the SHA-256 of the tape
/// file's bytes. The fixture file, whose digest is that of the tape the tape writer prints for the workload and
/// the seed, is read. A file whose header holds the digest of that tape with the key of its first open row
/// exchanged for another key of the population of the row's class is refused at line 1, on the volume and on
/// the wire: its rows are the fixture's own, and on the volume the other key is another offset of the device.
/// A member that is no digest of 64 lowercase hexadecimal digits names no tape's digest, and a header that
/// lacks the member, or holds it ahead of the plan's, holds other facts.
#[test]
fn a_file_that_was_run_by_another_tape_is_refused_at_its_header() {
    let mut bytes = Vec::new();
    tape::write(&workload(), 3, &mut bytes).expect("the fixture tape is written");
    let tape = String::from_utf8(bytes).expect("a tape is UTF-8");
    let digest = sha256::hex(tape.as_bytes());
    let members = |row: &str| -> Vec<String> {
        let inner = row.trim_matches(['[', ']']);
        inner.split(',').map(str::to_owned).collect()
    };
    let rows: Vec<&str> = tape.lines().collect();
    let opens = "{\"section\":\"open\"";
    let opened = rows.iter().position(|row| row.starts_with(opens)).unwrap();
    let first = members(rows[opened + 1]);
    let (key, class) = (&first[2], &first[3]);
    assert_eq!(
        rows[opened + 1],
        format!("[0,\"get\",{key},{class},1]"),
        "the first open row reads a key of the population"
    );
    let load = rows[2..opened].iter().map(|row| members(row));
    let other = load
        .filter(|row| &row[3] == class && &row[2] != key)
        .map(|row| row[2].clone())
        .next()
        .expect("the population holds another key of the class");
    let exchanged = tape.replacen(
        rows[opened + 1],
        &format!("[0,\"get\",{other},{class},1]"),
        1,
    );
    let stale = sha256::hex(exchanged.as_bytes());
    assert_ne!(stale, digest);
    let ran = "was run by another tape than the one of its workload and seed";
    let formless = "names no tape digest of 64 lowercase hexadecimal digits";
    for which in [Which::Volume, Which::Wire] {
        let facts = other_facts(which);
        let text = samples(which, 3);
        let member = format!("\"tape_sha256\":\"{digest}\"");
        assert!(
            line(&text, 1).ends_with(&format!(",{member}}}}}")),
            "the member stands last in the facts"
        );
        assert!(read(which, &text).is_ok(), "the workload's own tape");
        let with = |from: &str, to: &str| {
            assert!(line(&text, 1).contains(from), "{from}");
            refusal(
                which,
                &changed(&text, 1, |line| Some(line.replacen(from, to, 1))),
            )
        };
        let named = format!("\"tape_sha256\":\"{stale}\"");
        assert_eq!(with(&member, &named), (1, ran.to_owned()));
        for stated in [
            format!("\"{}\"", digest.to_uppercase()),
            format!("\"{}\"", &digest[1..]),
            "7".to_owned(),
        ] {
            let named = format!("\"tape_sha256\":{stated}");
            let refused = with(&member, &named);
            assert_eq!(refused, (1, formless.to_owned()), "{stated}");
        }
        assert_eq!(with(&format!(",{member}"), ""), (1, facts.clone()));
        let ahead = changed(&text, 1, |line| {
            let line = line.replacen(&format!(",{member}"), "", 1);
            let planned = ",\"plan_sha256\"";
            Some(line.replacen(planned, &format!(",{member}{planned}"), 1))
        });
        assert_eq!(refusal(which, &ahead), (1, facts));
    }
}

/// A part may close in the microsecond its last row ends in and begin in the microsecond the part before it
/// ends in, as a case's clock can read: the open part closed at its latest row's end is read, and is refused
/// closed a microsecond earlier; the part behind it is read begun at the open part's end.
#[test]
fn a_part_closes_at_its_last_row_s_end_and_begins_at_the_end_of_the_part_before_it() {
    for which in [Which::Volume, Which::Wire] {
        let text = samples(which, 3);
        let ends = text.lines().skip(2).take(3000).map(|row| stamps(row)[2]);
        let last = ends.max().expect("the open part holds rows");
        let closed = |end_us: u64| {
            changed(&text, 3003, |line| {
                Some(line.replace("6021000", &end_us.to_string()))
            })
        };
        assert!(read(which, &closed(last)).is_ok(), "closed at {last}");
        let reason = "the part open closes ahead of a row's end";
        assert_eq!(refusal(which, &closed(last - 1)), (3003, reason.to_owned()));
        let begun = changed(&text, 3004, |line| Some(line.replace("6021010", "6021000")));
        assert!(read(which, &begun).is_ok(), "begun at the open part's end");
    }
}

/// An open row that the tape intends behind the last microsecond a stamp holds is refused at its line: the
/// part begins 1,000 microseconds ahead of that microsecond, its first row is intended at the begin, and its
/// second, 2,000 microseconds on, has no stamp.
#[test]
fn an_open_row_the_tape_intends_behind_the_last_stamp_is_refused_at_its_line() {
    let begin = u64::MAX - 1000;
    let text = changed(&samples(Which::Volume, 3), 2, |line| {
        Some(line.replace("\"begin_us\":1000", &format!("\"begin_us\":{begin}")))
    });
    let text = changed(&text, 3, |line| with_stamps(line, [begin; 3]));
    let text = changed(&text, 4, |line| with_stamps(line, [u64::MAX; 3]));
    let reason = "is intended by the tape behind the last microsecond a stamp holds";
    assert_eq!(refusal(Which::Volume, &text), (4, reason.to_owned()));
}

/// A source of bytes that do not read is refused at their line: a header and a row that hold a byte of no UTF-8
/// are no JSON values, and a source whose read fails behind the header is not read at line 2.
#[test]
fn a_source_of_bytes_that_do_not_read_is_refused_at_their_line() {
    struct Failing;
    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the source fails"))
        }
    }
    let (workload, volume) = (workload(), samples(Which::Volume, 3));
    let refused = |bytes: &[u8]| {
        let refused = read_from(Which::Volume, bytes, &workload).unwrap_err();
        (refused.line, refused.reason)
    };
    let kind = volume.find("\"io2\"").unwrap() + 1;
    let mut bytes = volume.clone().into_bytes();
    bytes[kind] = 0xff;
    let reason = format!("is no JSON value: byte {kind}: invalid UTF-8");
    assert_eq!(refused(&bytes), (1, reason));
    let third = volume.match_indices('\n').nth(1).unwrap().0 + 1;
    let op = line(&volume, 3).find("\"read\"").unwrap() + 1;
    let mut bytes = volume.clone().into_bytes();
    bytes[third + op] = 0xff;
    let reason = format!("is no JSON value: byte {op}: invalid UTF-8");
    assert_eq!(refused(&bytes), (3, reason));
    let header = format!("{}\n", line(&volume, 1));
    let source = BufReader::new(header.as_bytes().chain(Failing));
    let unread = read_from(Which::Volume, source, &workload).unwrap_err();
    assert_eq!(
        (unread.line, unread.reason.as_str()),
        (2, "is not read: the source fails")
    );
}

/// The volume's fixture file of seed 3 as a run of an arm of the raw volume case writes it. With `held`, the
/// facts state the held read at the end of the fixture's span of 1 GiB, and the line of its counts, `held`'s
/// `ok` and `error`, stands behind the open part's closing line. With `reads_only` the facts state the member,
/// the open part holds its reads alone, and the file ends behind the part `read`.
pub(crate) fn armed(held: Option<(u64, u64)>, reads_only: bool) -> String {
    let mut facts = String::from("\"large_commands\":1,");
    if held.is_some() {
        facts.push_str("\"held_read_offset_bytes\":1073741824,");
    }
    if reads_only {
        facts.push_str("\"reads_only\":true,");
    }
    let text = samples(Which::Volume, 3).replacen("\"large_commands\":1,", &facts, 1);
    let mut out = String::new();
    for line in text.lines() {
        if reads_only && line.starts_with("{\"part\":\"write-1\"") {
            break;
        }
        // Ahead of the write parts a write is a row of the open part.
        if reads_only && line.contains(",\"write\",") {
            continue;
        }
        out.push_str(&format!("{line}\n"));
        if let (Some((ok, failed)), true) =
            (held, line.starts_with("{\"part\":\"open\",\"end_us\""))
        {
            out.push_str(&format!(
                "{{\"held_read\":{{\"ok\":{ok},\"error\":{failed}}}}}\n"
            ));
        }
    }
    out
}

/// The reader takes a volume's file of each arm of the raw volume case. A run that held a read: the five parts
/// of the default run's file, row for row, and the held reads by outcome from the line behind the open part,
/// which are no rows. A run that wrote nothing: the parts `open`, `read-1` and `read` alone, the open part with
/// the tape's 2,211 reads of its 3,000 rows in the tape's order, and the read parts as the default run's. A run
/// of both arms holds both. The header stands as written, with the arm's members ahead of the plan's digest.
#[test]
fn the_reader_takes_a_volume_s_file_of_each_arm() {
    let default = read(Which::Volume, &samples(Which::Volume, 3)).unwrap();
    assert_eq!(
        (
            default.parts().len(),
            default.held_read(),
            default.reads_only()
        ),
        (5, None, false)
    );
    let held = read(Which::Volume, &armed(Some((7, 2)), false)).unwrap();
    assert_eq!(held.held_read(), Some(HeldRead { ok: 7, failed: 2 }));
    assert_eq!((held.parts(), held.reads_only()), (default.parts(), false));
    let stated = r#""large_commands":1,"held_read_offset_bytes":1073741824,"install_patches":""#;
    assert!(held.header().contains(stated), "{}", held.header());
    let reads: Vec<Sample> = default.open().samples().to_vec();
    let reads: Vec<Sample> = reads.into_iter().filter(|row| !row.above()).collect();
    assert_eq!(reads.len(), 2211);
    for (counts, facts) in [
        (
            None,
            r#""large_commands":1,"reads_only":true,"install_patches":""#,
        ),
        (
            Some((1, 0)),
            r#""large_commands":1,"held_read_offset_bytes":1073741824,"reads_only":true,"install_patches":""#,
        ),
    ] {
        let raw = read(Which::Volume, &armed(counts, true)).unwrap();
        assert!(raw.header().contains(facts), "{}", raw.header());
        let counted = counts.map(|(ok, failed)| HeldRead { ok, failed });
        assert_eq!((raw.held_read(), raw.reads_only()), (counted, true));
        let named: Vec<_> = raw.parts().iter().map(Part::name).collect();
        assert_eq!(named, ["open", "read-1", "read"]);
        assert_eq!(raw.open().samples(), reads);
        assert_eq!(raw.parts()[1..], default.parts()[1..3]);
        assert_eq!(raw.rate(false), default.rate(false));
    }
}

/// The reader holds a volume's file to the arm its header states, and to no other. The line of a held read's
/// counts is refused under a header that states none, and is owed, in its form and with one held read or more,
/// under a header that states one. A held read stands at the end of the workload's span and nowhere else,
/// `reads_only` is `true` or absent, and the arm's members stand in the case's order. A file of the default
/// run's parts is refused under a header that states a run that wrote nothing, at its open part's first write,
/// which stands where the tape's next read is owed, and behind its part `read`; a file of the reads alone is
/// refused under the default run's header at the read that stands in that write's place. Under the header of
/// a run that wrote nothing the open part
/// holds each of the tape's reads and no row more. The wire's header takes no member of an arm.
#[test]
fn a_volume_s_file_is_held_to_the_arm_its_header_states() {
    let refused = |text: &str| refusal(Which::Volume, text);
    let (default, held) = (samples(Which::Volume, 3), armed(Some((7, 2)), false));
    let counted = "{\"held_read\":{\"ok\":7,\"error\":2}}\n";
    let unheld = held.replacen("\"held_read_offset_bytes\":1073741824,", "", 1);
    assert_eq!(
        refused(&unheld),
        (3004, "does not open the part read-1".to_owned())
    );
    let owed = "is no line of a held read's counts, which stands behind the open part of a run that held a read";
    assert_eq!(
        refused(&held.replacen(counted, "", 1)),
        (3004, owed.to_owned())
    );
    for other in [
        "{\"held_read\":{\"error\":2,\"ok\":7}}\n",
        "{\"held_read\":{\"ok\":7}}\n",
        "{\"held_read\":{\"ok\":7,\"error\":\"2\"}}\n",
        "{\"held_read\":{\"ok\":7,\"error\":2},\"part\":\"open\"}\n",
    ] {
        assert_eq!(
            refused(&held.replacen(counted, other, 1)),
            (3004, owed.to_owned()),
            "{other}"
        );
    }
    let none =
        "counts no held read, and the raw volume case counts one or more in a run that held a read";
    let empty = held.replacen(counted, "{\"held_read\":{\"ok\":0,\"error\":0}}\n", 1);
    assert_eq!(refused(&empty), (3004, none.to_owned()));
    let failed = held.replacen(counted, "{\"held_read\":{\"ok\":0,\"error\":1}}\n", 1);
    let failed = read(Which::Volume, &failed).unwrap().held_read();
    assert_eq!(failed, Some(HeldRead { ok: 0, failed: 1 }));
    let other = other_facts(Which::Volume);
    let other = other.as_str();
    let both = armed(Some((7, 2)), true);
    let (at, only) = (
        "\"held_read_offset_bytes\":1073741824,",
        "\"reads_only\":true,",
    );
    for (text, reason) in [
        (
            held.replacen(at, "\"held_read_offset_bytes\":1073741312,", 1),
            "states a held read at byte 1073741312, and the raw volume case holds the block at the end of the span, byte 1073741824",
        ),
        (
            held.replacen(at, "\"held_read_offset_bytes\":\"1073741824\",", 1),
            other,
        ),
        (
            both.replacen(only, "\"reads_only\":false,", 1),
            "states reads_only as another value than true, which the raw volume case states of a run that wrote nothing and of no other",
        ),
        (
            both.replacen(&format!("{at}{only}"), &format!("{only}{at}"), 1),
            other,
        ),
        // A member of the arm behind the tape's digest, the facts' last member.
        (
            default.replacen("\"}}", "\",\"reads_only\":true}}", 1),
            other,
        ),
    ] {
        assert_eq!(refused(&text), (1, reason.to_owned()));
    }
    // The open part's first write and the first read behind it, with the sends the tape intends them at.
    let open = taped(3).open;
    let first = open.iter().position(|row| row.1).unwrap();
    let next = first + open[first..].iter().position(|row| !row.1).unwrap();
    let (write_us, read_us) = (BEGIN_US + open[first].0, BEGIN_US + open[next].0);
    let wrote = default.replacen(
        "\"large_commands\":1,",
        "\"large_commands\":1,\"reads_only\":true,",
        1,
    );
    let reason = format!("is intended at {write_us}, and the tape gives {read_us}");
    assert_eq!(refused(&wrote), (3 + first, reason));
    let reads = armed(None, true);
    let reason = format!("is intended at {read_us}, and the tape gives {write_us}");
    assert_eq!(refused(&reads.replacen(only, "", 1)), (3 + first, reason));
    let (_, parts) = default.split_once("{\"part\":\"write-1\"").unwrap();
    let five = format!("{reads}{{\"part\":\"write-1\"{parts}");
    assert_eq!(
        refused(&five),
        (
            reads.lines().count() + 1,
            "stands behind the last part".to_owned()
        )
    );
    // The open part of the reads alone closes at line 2,214, behind its 2,211 rows.
    let short = changed(&reads, 2213, |_| None);
    let count = "the part open holds another count of rows than the reads of the open section's steady span";
    assert_eq!(refused(&short), (2213, count.to_owned()));
    let long = changed(&reads, 2213, |line| Some(format!("{line}\n{line}")));
    let behind = "stands behind the last row of the open section's steady span";
    assert_eq!(refused(&long), (2214, behind.to_owned()));
    let wire = samples(Which::Wire, 3).replacen(
        "\"install_patches\"",
        "\"reads_only\":true,\"install_patches\"",
        1,
    );
    assert_eq!(refusal(Which::Wire, &wire), (1, other_facts(Which::Wire)));
}

impl Raw {
    /// The cases' accessor of a rate part, for files that hold five parts: [`Raw::rate_part`] of a part the
    /// file holds.
    pub(crate) fn rate(&self, above: bool) -> &Part {
        let held = self.rate_part(above);
        held.expect("a file of five parts holds each rate part")
    }
}

/// The rate part of an operation is a value for every file the reader accepts. A file of a run that wrote
/// nothing holds no write part, so its write's rate part is `None` and its read's the part `read`; the default
/// run's file holds both.
#[test]
fn the_write_s_rate_part_of_a_file_of_three_parts_is_none() {
    let reads = read(Which::Volume, &armed(None, true)).unwrap();
    assert_eq!((reads.parts().len(), reads.rate_part(true)), (3, None));
    assert_eq!(reads.rate_part(false).map(Part::name), Some("read"));
    let default = read(Which::Volume, &samples(Which::Volume, 3)).unwrap();
    assert_eq!(default.rate_part(true).map(Part::name), Some("write"));
}

/// `raw` with `part` in the place of its part `at`, for the cases of the modules that read an accepted file.
pub(crate) fn with_part(mut raw: Raw, at: usize, part: Part) -> Raw {
    raw.parts[at] = part;
    raw
}

/// The three lines of a reading of the statistics page that returned a page, `at` a part's `open` or `close`,
/// as the raw volume case writes them: the stamps and the sequence number given, ten counters that differ
/// from each other, two bins of reads and one of writes.
pub(crate) fn page_lines(at: &str, (asked_us, returned_us, sequence): (u64, u64, u64)) -> String {
    format!(
        "{{\"page\":\"{at}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},\"read\":{{\"ops\":11,\"bytes\":13,\"time_us\":15}},\"write\":{{\"ops\":12,\"bytes\":14,\"time_us\":16}},\"exceeded\":{{\"volume_iops_us\":17,\"volume_throughput_us\":18,\"instance_iops_us\":19,\"instance_throughput_us\":20}}}}\n{{\"page_read_latency\":[[0,128,5],[128,256,7]]}}\n{{\"page_write_latency\":[[256,512,9]]}}\n"
    )
}

/// What the reader keeps of [`page_lines`] with those stamps and that sequence number, member for member.
pub(crate) fn page_read((asked_us, returned_us, sequence): (u64, u64, u64)) -> Page {
    Ok(Counters {
        asked_us,
        returned_us,
        sequence,
        read: [11, 13, 15],
        write: [12, 14, 16],
        exceeded: [17, 18, 19, 20],
        read_latency: vec![[0, 128, 5], [128, 256, 7]],
        write_latency: vec![[256, 512, 9]],
    })
}

/// The begin or the end of the part whose opening or closing line is `line`: the number of the line's member
/// `begin_us` or `end_us`, up to the comma or the brace that ends it, whatever member stands behind it.
fn part_stamp(line: &str) -> u64 {
    let named = ["\"begin_us\":", "\"end_us\":"];
    let (_, stamp) = named
        .iter()
        .find_map(|name| line.split_once(name))
        .expect("a part's line names its stamp");
    let end = stamp.find([',', '}']).expect("a part's line is an object");
    stamp[..end].parse().expect("a stamp is a number")
}

/// A volume's file `text` with both readings of the statistics page at every part, as the raw volume case
/// writes them: the open reading asked 6 microseconds and returned 5 ahead of the part's begin, the close
/// reading asked 1 microsecond and returned 2 behind its end, under the sequence numbers 1, 2 and on in the
/// file's order. `text` holds its parts 10 microseconds apart, as the fixture files do.
pub(crate) fn paged(text: &str) -> String {
    let (mut out, mut sequence) = (String::new(), 0);
    for line in text.lines() {
        let (opens, closes) = (
            line.contains(",\"begin_us\":"),
            line.contains(",\"end_us\":"),
        );
        if opens {
            sequence += 1;
            let begin_us = part_stamp(line);
            out.push_str(&page_lines("open", (begin_us - 6, begin_us - 5, sequence)));
        }
        out.push_str(&format!("{line}\n"));
        if closes && line.starts_with("{\"part\":") {
            sequence += 1;
            let end_us = part_stamp(line);
            out.push_str(&page_lines("close", (end_us + 1, end_us + 2, sequence)));
        }
    }
    out
}

/// The reader takes a volume's file that holds both readings of the statistics page at every part, and one
/// that holds a page line at none. Of the first it keeps each reading member for member, the open reading
/// ahead of the part's opening line and the close reading behind its closing line, with no look, and the
/// parts' rows as the file without page lines holds them; in a run that held a read the line of its counts
/// stands behind the open part's close reading. Of the second each part holds no reading. A file with a page
/// line at some parts alone is refused where the mix shows: a reading missing at a part of a file whose first
/// part holds one, at the line that stands in its place, and a page line at a part of a file whose first part
/// holds none. The wire's file holds no page line.
#[test]
fn a_volume_s_file_holds_both_readings_at_every_part_or_a_page_line_at_none() {
    let plain = samples(Which::Volume, 3);
    let (bare, held) = (read(Which::Volume, &plain).unwrap(), paged(&plain));
    assert!(bare.parts().iter().all(|part| part.pages().is_none()));
    let raw = read(Which::Volume, &held).unwrap();
    assert_eq!(raw.parts().len(), 5);
    for (place, (part, unpaged)) in raw.parts().iter().zip(bare.parts()).enumerate() {
        let (begin_us, end_us, first) = (part.begin_us(), part.end_us(), 2 * place as u64 + 1);
        let pages = Pages {
            open: page_read((begin_us - 6, begin_us - 5, first)),
            close: page_read((end_us + 1, end_us + 2, first + 1)),
            look: None,
            unanswered: false,
        };
        assert_eq!(part.pages(), Some(&pages), "the part {}", part.name());
        assert_eq!(part.samples(), unpaged.samples());
    }
    let armed = read(Which::Volume, &paged(&armed(Some((7, 2)), true))).unwrap();
    assert_eq!(armed.held_read(), Some(HeldRead { ok: 7, failed: 2 }));
    assert!(armed.parts().len() == 3 && armed.parts().iter().all(|part| part.pages().is_some()));
    // The open reading of the part `read-1` stands at the lines 3,010 to 3,012 of the file with both
    // readings: the header and the open part's 3 + 1 + 3,000 + 1 + 3 lines stand ahead of it.
    let lines: Vec<&str> = held.lines().collect();
    assert!(
        lines[3009].starts_with("{\"page\":\"open\"")
            && lines[3012].starts_with("{\"part\":\"read-1\"")
    );
    let unread = |at: &str, name: &str| {
        format!(
            "is no {at} reading of the statistics page of the part {name}, and the file holds both readings of every part"
        )
    };
    assert_eq!(
        refusal(Which::Volume, &without(&held, 3010..=3012)),
        (3010, unread("open", "read-1"))
    );
    // The part `read-1` holds 250 rows, so its closing line is line 3,264 and its close reading follows.
    assert!(lines[3263].starts_with("{\"part\":\"read-1\",\"end_us\""));
    assert_eq!(
        refusal(Which::Volume, &without(&held, 3265..=3267)),
        (3265, unread("close", "read-1"))
    );
    let last = lines.len();
    assert_eq!(
        refusal(Which::Volume, &without(&held, last - 2..=last)),
        (last - 2, unread("close", "write"))
    );
    let mix = {
        "is a page line, and the file holds none at its first part: a volume's file holds both readings of the statistics page at every part or a page line at none".to_owned()
    };
    // The same file with no reading at its open part: the first page line stands ahead of the part `read-1`.
    let later = without(&held, 2..=4);
    let later = later.replacen(&page_lines("close", (6_021_001, 6_021_002, 2)), "", 1);
    assert_eq!(refusal(Which::Volume, &later), (3004, mix.clone()));
    // The file without page lines holds 4,911 lines: a page line behind its last part stands at line 4,912.
    let closed = format!(
        "{plain}{}",
        page_lines("close", (10_021_041, 10_021_042, 1))
    );
    assert_eq!(refusal(Which::Volume, &closed), (4912, mix.clone()));
    // The page line is told by its first member: with white space inside it, it is refused as one.
    let spaced = closed.replacen("{\"page\":\"close\",", "{ \"page\":\"close\",", 1);
    assert_eq!(refusal(Which::Volume, &spaced), (4912, mix));
    let wire = paged(&samples(Which::Wire, 3));
    assert_eq!(
        refusal(Which::Wire, &wire),
        (2, "does not open the part open".to_owned())
    );
}

/// The reason the raw volume case writes for a reading it did not ask.
pub(crate) const UNASKED: &str =
    "no page is asked behind a reading that did not return or came out of sequence";

/// The one line of a reading that gave no page, `at` a part's `open` or `close`, as the raw volume case
/// writes it: its state and its reason.
fn failed_line(at: &str, state: &str, reason: &str) -> String {
    format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n")
}

/// A volume's file `text` as a run writes it whose reading `from`, counted from 0 in the file's order, did
/// not return or came out of sequence: each reading ahead of it as [`paged`] writes it, that reading as one
/// line with the state and the reason of `first`, each later one as `unasked` with [`UNASKED`], and ahead of
/// the open reading of each part behind that reading the line of a look, 3 microseconds ahead of the part's
/// begin, with the next word of `commands`.
pub(crate) fn silent_from(
    text: &str,
    from: usize,
    (state, reason): (&str, &str),
    commands: &[&str],
) -> String {
    let (mut out, mut commands, mut reading) = (String::new(), commands.iter(), 0);
    let one =
        |at: &str, reading: usize, (asked_us, returned_us): (u64, u64)| match reading.cmp(&from) {
            std::cmp::Ordering::Less => page_lines(at, (asked_us, returned_us, reading as u64 + 1)),
            std::cmp::Ordering::Equal => failed_line(at, state, reason),
            std::cmp::Ordering::Greater => failed_line(at, "unasked", UNASKED),
        };
    for line in text.lines() {
        if line.contains(",\"begin_us\":") {
            let begin_us = part_stamp(line);
            if reading > from {
                let (at_us, command) = (begin_us - 3, commands.next().unwrap());
                out.push_str(&format!(
                    "{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"{command}\"}}}}\n"
                ));
            }
            out.push_str(&one("open", reading, (begin_us - 6, begin_us - 5)));
            reading += 1;
        }
        out.push_str(&format!("{line}\n"));
        if line.starts_with("{\"part\":") && line.contains(",\"end_us\":") {
            let end_us = part_stamp(line);
            out.push_str(&one("close", reading, (end_us + 1, end_us + 2)));
            reading += 1;
        }
    }
    out
}

/// [`silent_from`] the file's first reading: every reading is one line, and each of the four later parts
/// holds its look.
pub(crate) fn silent(text: &str, first: (&str, &str), commands: [&str; 4]) -> String {
    silent_from(text, 0, first, &commands)
}

/// `text` with the `state` taken out of each failed page line: the form the raw volume case wrote ahead of
/// that member.
pub(crate) fn unstated(text: &str) -> String {
    let line = |line: &str| match line.split_once(",\"state\":\"") {
        Some((page, rest)) if line.starts_with("{\"page\":") => {
            let (_, reason) = rest.split_once("\",").expect("a state ahead of its reason");
            format!("{page},{reason}\n")
        }
        _ => format!("{line}\n"),
    };
    text.lines().map(line).collect()
}

/// The reason the raw volume case writes for a reading that did not return, asked at 994.
const LATE: &str = "the reading asked at 994 did not return inside 1000000 microseconds";

/// The volume's fixture file with every stamp from its open part's begin on moved a second on: the rows of a
/// run whose first reading, asked at 994, did not return inside the case's bound of a second, so the open
/// part begins at 1,001,000, behind that reading's deadline at 1,000,994.
pub(crate) fn overdue() -> String {
    shifted(&samples(Which::Volume, 3), 2, 1_000_000)
}

/// A reading that gave no page is kept as its reason, and a look as its stamp and its word. In a file whose
/// first reading did not return, every reading holds its reason, the first the one of the unanswered reading
/// and each later one the one of a reading the case did not ask, and each part behind the first holds its
/// look: `not ended` ahead of `read-1` and `ended` from `read` on. A reading that failed with another reason
/// stands beside readings that returned a page and is followed by no look. The reader holds a look to the
/// case's latch: at each part behind a reading that did not return or came out of sequence, at no other
/// part, and beside no reading that returned a page.
#[test]
fn a_reading_that_gave_no_page_holds_its_reason_and_a_look_its_place() {
    let plain = samples(Which::Volume, 3);
    let words = ["not ended", "ended", "ended", "ended"];
    let quiet = silent(&overdue(), ("unanswered", LATE), words);
    let raw = read(Which::Volume, &quiet).unwrap();
    let unasked: Page = Err(UNASKED.to_owned());
    for (place, part) in raw.parts().iter().enumerate() {
        let look = place.checked_sub(1).map(|at| Look {
            at_us: part.begin_us() - 3,
            ended: at > 0,
        });
        let open = match place {
            0 => Err(LATE.to_owned()),
            _ => unasked.clone(),
        };
        let pages = Pages {
            open,
            close: unasked.clone(),
            look,
            // The open part began behind the reading that did not return, and `read-1` behind a look that
            // read `not ended`: a page command may stand beside the rows of those two parts alone.
            unanswered: place < 2,
        };
        assert_eq!(part.pages(), Some(&pages), "the part {}", part.name());
    }
    // One reading failed, the close reading of the part `read`, the sixth of the file, and no look follows.
    let held = paged(&plain);
    let status = "the page command completed with the status word 0x0004";
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let failed = held.replacen(&sixth, &failed_line("close", "failed", status), 1);
    let raw = read(Which::Volume, &failed).unwrap();
    let closes: Vec<bool> = raw
        .parts()
        .iter()
        .map(|part| part.pages().unwrap().close.is_ok())
        .collect();
    assert_eq!(closes, [true, true, false, true, true]);
    assert_eq!(
        raw.parts()[2].pages().unwrap().close,
        Err(status.to_owned())
    );
    assert!(
        raw.parts()
            .iter()
            .all(|part| part.pages().unwrap().look.is_none())
    );
    // A look behind a close reading that returned a page: ahead of the open reading of the part `read-1`,
    // line 3,010 of the file with both readings.
    let look =
        |at_us: u64| format!("{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"ended\"}}}}\n");
    let opened = page_lines("open", (6_021_004, 6_021_005, 3));
    let looked = held.replacen(&opened, &format!("{}{opened}", look(6_021_003)), 1);
    let reason = "the part read-1 holds a look, and no reading before it did not return or came out of sequence";
    assert_eq!(refusal(Which::Volume, &looked), (3010, reason.to_owned()));
    // In the file of the reading that did not return, each reading is one line: the look of the part `read`
    // stands at line 3,261. Without it the open reading stands in its place.
    let third = look(8_021_017);
    assert_eq!(line(&quiet, 3261), third.trim_end());
    let reason = "the part read holds no look, and a reading before it did not return or came out of sequence";
    assert_eq!(
        refusal(Which::Volume, &quiet.replacen(&third, "", 1)),
        (3261, reason.to_owned())
    );
    // A reading that returned a page behind the one that did not return: the close reading of the part
    // `read-1`, at line 3,260.
    let closed = format!(
        "{{\"part\":\"read-1\",\"end_us\":8021010}}\n{}",
        failed_line("close", "unasked", UNASKED)
    );
    let returned = format!(
        "{{\"part\":\"read-1\",\"end_us\":8021010}}\n{}",
        page_lines("close", (8_021_011, 8_021_012, 1))
    );
    let reason = "the close reading of the part read-1 returned a page behind a reading that did not return or came out of sequence, where the raw volume case asks no page";
    assert_eq!(
        refusal(Which::Volume, &quiet.replacen(&closed, &returned, 1)),
        (3260, reason.to_owned())
    );
}

/// Whether the open and the close reading of one part returned a page, with the part's look.
type Shape = (bool, bool, Option<Look>);

/// What the reader makes of the volume's file `text`, apart from the words of each reason: each part's
/// [`Shape`], or the refusal's line and sentence.
fn admitted(text: &str) -> Result<Vec<Shape>, (usize, String)> {
    let raw = read(Which::Volume, text).map_err(|refused| (refused.line, refused.reason))?;
    let shape = |part: &Part| {
        let pages = part.pages().expect("a file with page lines");
        (pages.open.is_ok(), pages.close.is_ok(), pages.look)
    };
    Ok(raw.parts().iter().map(shape).collect())
}

/// The reader holds the raw volume case's latch by the `state` of each failed line. It takes a file of each
/// state the case writes into a file it completed: the file above whose first reading did not return and
/// the one with a reading that `failed` beside pages; a file whose first reading came out of sequence, with
/// each later reading `unasked` behind its look; and one whose fourth reading, the close reading of `read-1`,
/// came out of sequence, with the three readings ahead of it as pages and a look from `read` on. A file
/// that holds a reading that is `lost` is refused at that reading, by the state: the case ends its run
/// there with no line of the part written, so both the file whose ninth reading is `lost`, the open reading
/// of `write` with the part's rows behind it, and the file whose last reading is `lost`, behind its part's
/// closing line, are files the case did not complete, where a reader that took `lost` for another failure
/// would take both and give their lines. Each other order of lines the case cannot write is
/// refused at the line that shows it: the first look left out, which no look of an earlier part shows; a
/// look that reads `not ended` behind one that read `ended`; another state than `unasked` behind the reading
/// that did not return; `unasked` with no such reading before it; a look behind a reading that `failed`,
/// which set no latch; and a state outside the closed set, by its word.
#[test]
fn the_reader_holds_the_case_s_latch_by_the_state_of_each_failed_line() {
    let plain = samples(Which::Volume, 3);
    let stray = "the reading came out of sequence, as number 7 behind number 5";
    let words = ["not ended", "ended", "ended", "ended"];
    let looks = |shape: &[Shape]| -> Vec<Option<bool>> {
        let ended = |(_, _, look): &Shape| look.map(|look| look.ended);
        shape.iter().map(ended).collect()
    };
    let first = admitted(&silent(&plain, ("out-of-sequence", stray), words)).unwrap();
    assert!(first.iter().all(|(open, close, _)| !open && !close));
    assert_eq!(
        looks(&first),
        [None, Some(false), Some(true), Some(true), Some(true)]
    );
    let later = ["not ended", "not ended", "ended"];
    let middle = silent_from(&plain, 3, ("out-of-sequence", stray), &later);
    let raw = read(Which::Volume, &middle).unwrap();
    assert_eq!(raw.parts()[1].pages().unwrap().close, Err(stray.to_owned()));
    let shape = admitted(&middle).unwrap();
    let returned: Vec<(bool, bool)> = shape
        .iter()
        .map(|(open, close, _)| (*open, *close))
        .collect();
    assert_eq!(
        returned,
        [
            (true, true),
            (true, false),
            (false, false),
            (false, false),
            (false, false)
        ]
    );
    assert_eq!(
        looks(&shape),
        [None, None, Some(false), Some(false), Some(true)]
    );
    // The latch is taken at a part's begin: `read-1`, whose own close reading set it, began with none, the
    // two parts behind a look that read `not ended` began behind it, and `write` behind one that read `ended`.
    let began = |part: &Part| part.pages().unwrap().unanswered;
    let began: Vec<bool> = raw.parts().iter().map(began).collect();
    assert_eq!(began, [false, false, true, true, false]);
    // The file with both readings at every part holds 4,941 lines: the last close reading stands at the
    // lines 4,939 to 4,941, behind its part's closing line, and the open reading of the part `write` at the
    // lines 4,534 to 4,536, ahead of the part's opening line and its rows.
    let held = paged(&plain);
    assert_eq!(held.lines().count(), 4941);
    let gone = "the driver's device is gone with the code 6";
    let lost = |at: &str| {
        format!(
            "the {at} reading of the part write holds the state \"lost\", and the raw volume case ends its run at a reading that finds the device lost, with neither reading and no line of that part written"
        )
    };
    let tenth = page_lines("close", (10_021_041, 10_021_042, 10));
    let last = held.replacen(&tenth, &failed_line("close", "lost", gone), 1);
    assert_eq!(refusal(Which::Volume, &last), (4939, lost("close")));
    let ninth = page_lines("open", (9_021_034, 9_021_035, 9));
    let rows = held.replacen(&ninth, &failed_line("open", "lost", gone), 1);
    assert_eq!(refusal(Which::Volume, &rows), (4534, lost("open")));
    // In the file whose first reading did not return each reading is one line: the open part's close reading
    // stands at line 3,005, the look of `read-1` at line 3,006 and the look of `read` at line 3,261.
    let late = overdue();
    let quiet = silent(&late, ("unanswered", LATE), words);
    let look = |at_us: u64, command: &str| {
        format!("{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"{command}\"}}}}\n")
    };
    let unasked = failed_line("close", "unasked", UNASKED);
    let status = "the page command completed with the status word 0x0004";
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let failed = held.replacen(&sixth, &failed_line("close", "failed", status), 1);
    let seventh = page_lines("open", (8_021_024, 8_021_025, 7));
    let other = |state: &str| {
        format!(
            "the close reading of the part open holds the state {state:?} behind a reading that did not return or came out of sequence, where the raw volume case asks no page and writes each reading as unasked"
        )
    };
    for (file, at, reason) in [
        (
            quiet.replacen(&look(7_021_007, "not ended"), "", 1),
            3006,
            "the part read-1 holds no look, and a reading before it did not return or came out of sequence".to_owned(),
        ),
        (
            silent(&late, ("unanswered", LATE), ["ended", "not ended", "ended", "ended"]),
            3261,
            "the part read holds a look that reads not ended, and a look before it read ended".to_owned(),
        ),
        (
            quiet.replacen(&unasked, &failed_line("close", "failed", UNASKED), 1),
            3005,
            other("failed"),
        ),
        (
            quiet.replacen(&unasked, &failed_line("close", "unanswered", UNASKED), 1),
            3005,
            other("unanswered"),
        ),
        (
            quiet.replacen(&unasked, &failed_line("close", "out-of-sequence", UNASKED), 1),
            3005,
            other("out-of-sequence"),
        ),
        (
            held.replacen(&sixth, &unasked, 1),
            4273,
            "the close reading of the part read holds the state \"unasked\", and no reading before it did not return or came out of sequence".to_owned(),
        ),
        (
            failed.replacen(&seventh, &format!("{}{seventh}", look(8_021_023, "ended")), 1),
            4274,
            "the part write-1 holds a look, and no reading before it did not return or came out of sequence".to_owned(),
        ),
        (
            held.replacen(&sixth, &failed_line("close", "gone", status), 1),
            4273,
            "the close reading of the part read holds the state \"gone\", which is none of unanswered, out-of-sequence, unasked, lost and failed".to_owned(),
        ),
    ] {
        assert_eq!(refusal(Which::Volume, &file), (at, reason));
    }
}

/// The reader tells the states by `state` and by no word of `failed`. Under each state the words of the
/// reason are replaced by the words the case writes under another state, and the file is admitted as it
/// was: taken with the same pages and looks, or, under `lost`, refused at the same line with the same
/// sentence. A reader that told the states by those words would take the reading that `failed` under the
/// words of one that did not return for the latch and ask a look behind it, and would take the file whose
/// reading is `lost` under the words of a failed command.
#[test]
fn the_words_of_a_failed_line_change_no_admission() {
    let plain = samples(Which::Volume, 3);
    let words = ["not ended", "ended", "ended", "ended"];
    let stray = "the reading came out of sequence, as number 7 behind number 5";
    let status = "the page command completed with the status word 0x0004";
    let gone = "the driver's device is gone with the code 6";
    let held = paged(&plain);
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let ninth = page_lines("open", (9_021_034, 9_021_035, 9));
    let quiet = silent(&overdue(), ("unanswered", LATE), words);
    for (state, file, from, to) in [
        ("unanswered", quiet.clone(), LATE, UNASKED),
        (
            "out-of-sequence",
            silent(&plain, ("out-of-sequence", stray), words),
            stray,
            status,
        ),
        ("unasked", quiet, UNASKED, LATE),
        (
            "failed",
            held.replacen(&sixth, &failed_line("close", "failed", status), 1),
            status,
            LATE,
        ),
        (
            "lost",
            held.replacen(&ninth, &failed_line("open", "lost", gone), 1),
            gone,
            status,
        ),
    ] {
        let varied = file.replace(from, to);
        assert_ne!(varied, file, "{state}");
        assert_eq!(admitted(&file).is_ok(), state != "lost", "{state}");
        assert_eq!(admitted(&varied), admitted(&file), "{state}");
    }
}

/// A file whose failed page lines hold no `state` is of the form the raw volume case wrote ahead of that
/// member, and the reader takes it for its rows: the parts hold the rows of the file without page lines,
/// each reading of every part, one that returned a page among them, is stated as [`STATELESS`], no part
/// holds a look, and the file is of the first unit's form. So it is with the file whose first reading did not
/// return and with the one that holds one failed reading beside nine pages. The reader falls back for no
/// single line. A file that holds failed lines of both forms is refused at the first line of the second
/// form, here the open part's close reading at line 3,005, the file's second failed line. In a file of the
/// older form a row that is malformed, at line 4, and a failed line with a member more are refused as in
/// any file. A file with no page line and a file whose every reading returned a page hold no failed line:
/// the second reads the same in both forms, and the reader takes neither as the first unit's form.
#[test]
fn a_file_whose_failed_lines_hold_no_state_is_taken_for_its_rows() {
    let plain = samples(Which::Volume, 3);
    let late = overdue();
    let words = ["not ended", "ended", "ended", "ended"];
    let quiet = silent(&late, ("unanswered", LATE), words);
    let held = paged(&plain);
    let status = "the page command completed with the status word 0x0004";
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let failed = held.replacen(&sixth, &failed_line("close", "failed", status), 1);
    let unread = Pages {
        open: Err(STATELESS.to_owned()),
        close: Err(STATELESS.to_owned()),
        look: None,
        unanswered: false,
    };
    for (stated, rows) in [(&quiet, &late), (&failed, &plain)] {
        let bare = read(Which::Volume, rows).unwrap();
        let older = unstated(stated);
        assert!(&older != stated && !older.contains("\"state\""));
        let raw = read(Which::Volume, &older).unwrap();
        assert!(raw.first_unit() && !read(Which::Volume, stated).unwrap().first_unit());
        assert_eq!(raw.parts().len(), 5);
        for (part, unpaged) in raw.parts().iter().zip(bare.parts()) {
            assert_eq!(part.pages(), Some(&unread), "the part {}", part.name());
            assert_eq!(part.samples(), unpaged.samples());
        }
    }
    assert_eq!(unstated(&held), held);
    let unpaged = read(Which::Volume, &plain).unwrap();
    assert!(!unpaged.first_unit() && !read(Which::Volume, &held).unwrap().first_unit());
    let older = unstated(&quiet);
    let with = failed_line("close", "unasked", UNASKED);
    let without = unstated(&with);
    let both = "a file states it at each failed line or at none";
    assert_eq!(
        refusal(Which::Volume, &quiet.replacen(&with, &without, 1)),
        (
            3005,
            format!(
                "is a failed page line with no state, and the file holds one with a state: {both}"
            )
        )
    );
    assert_eq!(
        refusal(Which::Volume, &older.replacen(&without, &with, 1)),
        (
            3005,
            format!("is a failed page line with a state, and the file holds one with none: {both}")
        )
    );
    let torn = changed(&older, 4, |_| Some("[1,2]".to_owned()));
    assert_eq!(
        refusal(Which::Volume, &torn),
        (4, "is no row of six members".to_owned())
    );
    let more = without.replacen("}\n", ",\"sequence\":2}\n", 1);
    let formless = "is no close reading of the statistics page of the part open, and the file holds both readings of every part";
    assert_eq!(
        refusal(Which::Volume, &older.replacen(&without, &more, 1)),
        (3005, formless.to_owned())
    );
}

/// A file whose failed page lines hold no `state` names no reading that set the case's latch, and the
/// reader holds its looks to what needs no failure's text: the case looks only once the latch is set, and
/// asks no page from there on. Each of the four broken orders of looks and pages is refused at the line
/// that shows it, where a reader that holds no look of such a file to a latch takes all four for their rows.
///
/// Two of them stand in a file with one failed line, the fixture with both readings at every part and one
/// reading as a failed line with no state. A look behind a close reading that returned a page: the first
/// reading is the failed line, at line 2, the open part's close reading holds the lines 3,005 to 3,007 and
/// a look stands ahead of `read-1`, at line 3,008. A page beside a look: the open part's close reading is
/// the failed line, at line 3,007, a look stands behind it at line 3,008, and the open reading of `read-1`
/// returned a page, at line 3,009. The two others need a second look, which stands behind failed lines
/// alone: in the file whose every reading is one failed line, a part behind a look that holds none, `read`
/// with its look at line 3,261 taken out, and a look that reads `not ended` behind one that read `ended`,
/// at that line. The file whose fourth reading is its first failed line holds three pages ahead of its
/// first look and is taken.
#[test]
fn a_file_whose_failed_lines_hold_no_state_holds_its_looks_to_the_case_s_order() {
    let plain = samples(Which::Volume, 3);
    let look = |at_us: u64, command: &str| {
        format!("{{\"page_look\":{{\"at_us\":{at_us},\"command\":\"{command}\"}}}}\n")
    };
    let status = "the page command completed with the status word 0x0004";
    let held = paged(&plain);
    let third = page_lines("open", (6_021_004, 6_021_005, 3));
    let looked = held.replacen(&third, &format!("{}{third}", look(6_021_003, "ended")), 1);
    assert_ne!(looked, held);
    let one = |at: &str, stamps: (u64, u64, u64)| {
        let failed = unstated(&failed_line(at, "failed", status));
        let file = looked.replacen(&page_lines(at, stamps), &failed, 1);
        assert_eq!(file.matches("\"failed\"").count(), 1);
        file
    };
    let late = overdue();
    let quiet = |words| unstated(&silent(&late, ("unanswered", LATE), words));
    let older = quiet(["not ended", "ended", "ended", "ended"]);
    assert_eq!(
        line(&older, 3261),
        look(8_021_017, "ended").trim_end(),
        "the look of the part read"
    );
    let files = [
        (
            one("open", (994, 995, 1)),
            3008,
            "the part read-1 holds a look behind a close reading that returned a page, and the raw volume case looks only behind a reading that did not return or came out of sequence, behind which it asks no page",
        ),
        (
            one("close", (6_021_001, 6_021_002, 2)),
            3009,
            "the open reading of the part read-1 returned a page behind a reading that did not return or came out of sequence, where the raw volume case asks no page",
        ),
        (
            older.replacen(&look(8_021_017, "ended"), "", 1),
            3261,
            "the part read holds no look, and a reading before it did not return or came out of sequence",
        ),
        (
            quiet(["ended", "not ended", "ended", "ended"]),
            3261,
            "the part read holds a look that reads not ended, and a look before it read ended",
        ),
    ];
    // The four are judged together, so a reader that takes one of them shows which.
    let refused = files.iter().map(|(file, ..)| admitted(file).err());
    let expected = files
        .iter()
        .map(|(_, at, reason)| Some((*at, (*reason).to_owned())));
    assert_eq!(
        refused.collect::<Vec<_>>(),
        expected.collect::<Vec<_>>(),
        "a look behind a page, a page behind a look, a part with no look and a look that reads not ended"
    );
    let stray = "the reading came out of sequence, as number 7 behind number 5";
    let later = ["not ended", "not ended", "ended"];
    let middle = unstated(&silent_from(&plain, 3, ("out-of-sequence", stray), &later));
    assert!(read(Which::Volume, &middle).unwrap().first_unit());
}

/// A file of the first unit's form whose every reading returned a page holds no line that shows its form,
/// so the call names it. The reader states each reading of a file so named as [`NAMED`], with no look, and
/// keeps the parts' rows as it reads them from the same file with no name, which is a second unit's for it:
/// the named file is of the first unit's form, and none of its readings is stated as [`STATELESS`]. A file
/// whose failed lines hold no `state` reads under the name as it reads without it, each reading stated as
/// [`STATELESS`]. The name fits
/// no other file: a failed page line that holds a `state` is refused at its line, the open reading of
/// the open part at line 2 in one file and the sixth reading alone, behind five that returned a page, in
/// another, which reads with no name; and a file with no page line is refused at the line behind its
/// header, in the words of what the reader read there, and so is the file that lacks the open reading of
/// its open part alone. A line 2 that is no JSON value keeps its own fault under the name, with whole page
/// lines behind it: the reader says of no such line that the file holds no page line.
///
/// The case rejects a reader that takes the call's name for nothing: it would keep the page values of the
/// first file and take the files with a state and the one with no page line. It rejects as well a reader
/// that looks for a state at the file's first reading alone, and one that names a broken line 2 as a file
/// with no page line.
#[test]
fn a_file_that_the_call_names_as_the_first_unit_s_form_holds_no_state_and_both_readings() {
    let plain = samples(Which::Volume, 3);
    let held = paged(&plain);
    let named = read_named(&held).unwrap();
    assert!(named.first_unit() && !named.open_unread());
    let unread = Pages {
        open: Err(NAMED.to_owned()),
        close: Err(NAMED.to_owned()),
        look: None,
        unanswered: false,
    };
    let unnamed = read(Which::Volume, &held).unwrap();
    assert!(!unnamed.first_unit());
    assert_eq!(named.parts().len(), 5);
    for (part, kept) in named.parts().iter().zip(unnamed.parts()) {
        assert_eq!(part.pages(), Some(&unread), "the part {}", part.name());
        assert!(kept.pages().is_some_and(|pages| pages.open.is_ok()));
        assert_eq!(part.samples(), kept.samples());
    }
    let words = ["not ended", "ended", "ended", "ended"];
    let quiet = silent(&overdue(), ("unanswered", LATE), words);
    let older = unstated(&quiet);
    let both = read_named(&older).unwrap();
    assert!(both.first_unit());
    assert_eq!(both, read(Which::Volume, &older).unwrap());
    let stated = read_named(&quiet).expect_err("a state stands under the name");
    assert_eq!(
        (stated.line, stated.reason.as_str()),
        (
            2,
            "is a failed page line with a state, and the call names the file as the first unit's form, \
             whose failed page lines hold none"
        )
    );
    let bare = read_named(&plain).expect_err("no page line stands under the name");
    assert_eq!(
        (bare.line, bare.reason.as_str()),
        (
            2,
            "holds no page line behind its header, where the open reading of its first part stands, and \
             the call names the file as the first unit's form, which holds both readings of the \
             statistics page at every part"
        )
    );
    // The file that lacks its open part's open reading alone: its lines 2 to 4. The close reading of
    // that part and each later reading stand, and the reader says what it read at line 2.
    let opened = read_named(&without(&held, 2..=4)).expect_err("no open reading stands at line 2");
    assert_eq!((opened.line, opened.reason), (bare.line, bare.reason));
    // A state on a later reading alone: the sixth reading failed with its state, behind five readings
    // that returned a page.
    let status = "the page command completed with the status word 0x0004";
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let failed = failed_line("close", "failed", status);
    let later = held.replacen(&sixth, &failed, 1);
    assert!(read(Which::Volume, &later).is_ok());
    let ahead = later.find(&failed).expect("the failed line stands");
    let at = later[..ahead].matches('\n').count() + 1;
    assert!(
        at > 2,
        "the failed line stands behind readings that returned a page"
    );
    let stated = read_named(&later).expect_err("a later state stands under the name");
    assert_eq!(
        (stated.line, stated.reason.as_str()),
        (
            at,
            "is a failed page line with a state, and the call names the file as the first unit's form, \
             whose failed page lines hold none"
        )
    );
    // A line 2 that is no JSON value, with the file's page lines behind it.
    let (header, parts) = held.split_once('\n').expect("a header line");
    let broken = format!("{header}\n{{\"page\":\n{parts}");
    let fault = read_named(&broken).expect_err("a broken line stands under the name");
    assert_eq!(fault.line, 2);
    assert!(
        fault.reason.starts_with("is no JSON value: "),
        "{}",
        fault.reason
    );
    let unnamed = read(Which::Volume, &broken).expect_err("a broken line is refused");
    assert_eq!((fault.line, fault.reason), (unnamed.line, unnamed.reason));
}

/// The reader holds each page line to its form and the stamps of a part's page lines to the case's order.
/// Each file is the fixture with both readings at every part, changed in one place: in the lines 2 to 4, the
/// open part's open reading, asked at 994 and returned at 995 ahead of the part's begin at 1,000; in its
/// close reading at the lines 3,007 to 3,009, asked at 6,021,001 behind the part's end at 6,021,000; or in the
/// open reading of the part `read-1` at line 3,010, asked at 6,021,004. A line of bins holds 64 bins at the
/// most, and one of 64 bins of the longest figures stands inside the line bound and is read. A stamp out of
/// its order is refused at the line that holds it and not at a line behind its reading's: the close reading's
/// request at line 3,007, ahead of the reading's two lines of bins, the open reading's request of `read-1`
/// at line 3,010, ahead of its bins and the part's opening line, and a look's stamp at the look's line,
/// 3,006; a begin ahead of the stamp before it is refused at the part's opening line. A page returned
/// inside the case's bound of a reading, which is strict: the file's last reading, asked at 10,021,041, is
/// taken where it returned 999,999 microseconds behind and refused where it returned 1,000,000 behind, which
/// the case writes as a reading that did not return.
#[test]
fn a_page_line_is_held_to_its_form_and_its_stamps_to_the_case_s_order() {
    let held = paged(&samples(Which::Volume, 3));
    let last = page_lines("close", (10_021_041, 10_021_042, 10));
    let inside = held.replacen(&last, &page_lines("close", (10_021_041, 11_021_040, 10)), 1);
    let raw = read(Which::Volume, &inside).unwrap();
    let closed = raw.parts()[4].pages().unwrap().close.as_ref();
    assert_eq!(closed.map(|page| page.returned_us), Ok(11_021_040));
    let late = held.replacen(&last, &page_lines("close", (10_021_041, 11_021_041, 10)), 1);
    let bound = "the close reading of the part write returned 1000000 microseconds behind its request, and the raw volume case writes a reading that did not return inside 1000000 as one that gave no page";
    assert_eq!(refusal(Which::Volume, &late), (4939, bound.to_owned()));
    // A reading that did not return was written the bound or longer behind its request, so the first stamp
    // behind it stands that far behind the stamp ahead of it, and the bound is strict here too. The open
    // part's begin, at line 3 behind the first reading's one line, is taken 1,000,000 behind the clock's
    // zero and refused 999,999 behind. The look of `read-1`, at line 3,008 behind the open part's close
    // reading, is taken 1,000,000 behind that part's end and refused 999,999 behind, as it is 7 behind.
    let plain = samples(Which::Volume, 3);
    let words = ["not ended", "ended", "ended", "ended"];
    let waited = |part: &str, what: &str, waited_us: u64| {
        format!(
            "the part {part}: {what} stands {waited_us} microseconds behind the stamp ahead of a reading that did not return, and the raw volume case writes that state 1000000 or longer behind the reading's request"
        )
    };
    let first = |by: u64| silent(&shifted(&plain, 2, by), ("unanswered", LATE), words);
    assert!(read(Which::Volume, &first(999_000)).is_ok());
    assert_eq!(
        refusal(Which::Volume, &first(998_999)),
        (3, waited("open", "its begin", 999_999))
    );
    let second = |by: u64| {
        let late = shifted(&plain, 3004, by);
        silent_from(&late, 1, ("unanswered", LATE), &words)
    };
    assert!(read(Which::Volume, &second(999_993)).is_ok());
    for (by, waited_us) in [(999_992, 999_999), (0, 7)] {
        assert_eq!(
            refusal(Which::Volume, &second(by)),
            (3008, waited("read-1", "its look", waited_us))
        );
    }
    let refused = |from: &str, to: &str| {
        assert!(held.contains(from), "{from}");
        refusal(Which::Volume, &held.replacen(from, to, 1))
    };
    let unread = |at: &str, name: &str| {
        format!(
            "is no {at} reading of the statistics page of the part {name}, and the file holds both readings of every part"
        )
    };
    let first = "{\"page\":\"open\",\"asked_us\":994,\"returned_us\":995,\"sequence\":1,";
    for (from, to) in [
        (
            first,
            "{\"page\":\"close\",\"asked_us\":994,\"returned_us\":995,\"sequence\":1,",
        ),
        (
            first,
            "{\"page\":\"open\",\"returned_us\":995,\"asked_us\":994,\"sequence\":1,",
        ),
        (
            first,
            "{\"page\":\"open\",\"asked_us\":\"994\",\"returned_us\":995,\"sequence\":1,",
        ),
        (
            first,
            "{\"page\":\"open\",\"asked_us\":994,\"returned_us\":995,",
        ),
        (
            "\"read\":{\"ops\":11,\"bytes\":13,\"time_us\":15}",
            "\"read\":{\"ops\":11,\"bytes\":13}",
        ),
        (
            "\"instance_throughput_us\":20}}",
            "\"instance_throughput_us\":20},\"queue_length\":21}",
        ),
    ] {
        assert_eq!(refused(from, to), (2, unread("open", "open")), "{to}");
    }
    let failed = "{\"page\":\"open\",\"failed\":\"\"}\n";
    let empty = held.replacen(&page_lines("open", (994, 995, 1)), failed, 1);
    assert_eq!(refusal(Which::Volume, &empty), (2, unread("open", "open")));
    // A failed line with its state is held to its form as well: a reason of a character or more, a state
    // that is a text, and no member more or under another name.
    for failed in [
        "{\"page\":\"open\",\"state\":\"failed\",\"failed\":\"\"}\n",
        "{\"page\":\"open\",\"state\":4,\"failed\":\"the page command failed\"}\n",
        "{\"page\":\"open\",\"failed\":\"the page command failed\",\"state\":\"failed\"}\n",
        "{\"page\":\"open\",\"status\":\"failed\",\"failed\":\"the page command failed\"}\n",
        "{\"page\":\"close\",\"state\":\"failed\",\"failed\":\"the page command failed\"}\n",
    ] {
        let changed = held.replacen(&page_lines("open", (994, 995, 1)), failed, 1);
        let refused = refusal(Which::Volume, &changed);
        assert_eq!(refused, (2, unread("open", "open")), "{failed}");
    }
    let early = "the open reading of the part open returns ahead of its request or holds the sequence number 0";
    for to in [
        "{\"page\":\"open\",\"asked_us\":996,\"returned_us\":995,\"sequence\":1,",
        "{\"page\":\"open\",\"asked_us\":994,\"returned_us\":995,\"sequence\":0,",
    ] {
        assert_eq!(refused(first, to), (2, early.to_owned()), "{to}");
    }
    let bins =
        |name: &str| format!("is no line {name} of at most 64 bins behind a reading's counters");
    let (reads, writes) = (
        "{\"page_read_latency\":[[0,128,5],[128,256,7]]}\n",
        "{\"page_write_latency\":[[256,512,9]]}\n",
    );
    let crowded = format!(
        "{{\"page_read_latency\":[{}]}}\n",
        vec!["[0,1,2]"; 65].join(",")
    );
    for to in [
        "{\"page_read_latency\":[[0,128],[128,256,7]]}\n",
        "{\"page_read_latency\":[[0,128,4294967296]]}\n",
        "{\"page_read_latency\":[0,128,5]}\n",
        "{\"page_read_latency\":{}}\n",
        "{\"page_write_latency\":[[0,128,5],[128,256,7]]}\n",
        crowded.as_str(),
        "",
    ] {
        assert_eq!(refused(reads, to), (3, bins("page_read_latency")), "{to}");
    }
    assert_eq!(refused(writes, ""), (4, bins("page_write_latency")));
    let longest =
        vec!["[18446744073709551615,18446744073709551615,4294967295]"; PAGE_BINS].join(",");
    let longest = format!("{{\"page_write_latency\":[{longest}]}}\n");
    assert_eq!(longest.len() - 1, 3544);
    assert!(longest.len() - 1 <= LINE_MAX_BYTES);
    let raw = read(Which::Volume, &held.replacen(writes, &longest, 1)).unwrap();
    let Some(Ok(page)) = raw.open().pages().map(|pages| &pages.open) else {
        panic!("the open part's open reading returned a page");
    };
    assert_eq!(
        page.write_latency,
        vec![[u64::MAX, u64::MAX, u64::from(u32::MAX)]; PAGE_BINS]
    );
    for (from, to, at, fault) in [
        (
            first,
            "{\"page\":\"open\",\"asked_us\":994,\"returned_us\":1001,\"sequence\":1,",
            5,
            "the part open: its begin stands ahead of its open reading's return",
        ),
        (
            "{\"page\":\"close\",\"asked_us\":6021001,\"returned_us\":6021002,",
            "{\"page\":\"close\",\"asked_us\":6020999,\"returned_us\":6021002,",
            3007,
            "the part open: its close reading's request stands ahead of its end",
        ),
        (
            "{\"page\":\"open\",\"asked_us\":6021004,",
            "{\"page\":\"open\",\"asked_us\":6021001,",
            3010,
            "the part read-1: its open reading's request stands ahead of the part before it and its close reading",
        ),
    ] {
        assert_eq!(refused(from, to), (at, fault.to_owned()), "{to}");
    }
    // A look is held to its form, and its stamp to its place between the part before and its own part's
    // open reading: here in the file whose first reading came out of sequence, ahead of the part `read-1`,
    // which begins at 6,021,010 behind the open part's end at 6,021,000.
    let quiet = silent(
        &samples(Which::Volume, 3),
        ("out-of-sequence", "the reading came out of sequence"),
        ["ended"; 4],
    );
    let look = "{\"page_look\":{\"at_us\":6021007,\"command\":\"ended\"}}\n";
    // A page line and a look are told by their first member and not by their opening bytes: with white
    // space inside the first page line, and inside a look, the file reads as it did.
    let first_page = "{\"page\":\"open\",\"asked_us\":994,";
    let spaced = held.replacen(first_page, "{ \"page\" : \"open\", \"asked_us\":994,", 1);
    assert!(spaced != held);
    assert_eq!(
        read(Which::Volume, &spaced).unwrap(),
        read(Which::Volume, &held).unwrap()
    );
    let wide = "{ \"page_look\" : {\"at_us\":6021007, \"command\":\"ended\"}}\n";
    assert!(quiet.contains(look));
    assert_eq!(
        read(Which::Volume, &quiet.replacen(look, wide, 1)).unwrap(),
        read(Which::Volume, &quiet).unwrap()
    );
    let formless = "is no look at a page command ahead of the part read-1";
    for (to, at, fault) in [
        (
            "{\"page_look\":{\"at_us\":6021007,\"command\":\"unknown\"}}\n",
            3006,
            formless,
        ),
        (
            "{\"page_look\":{\"command\":\"ended\",\"at_us\":6021007}}\n",
            3006,
            formless,
        ),
        (
            "{\"page_look\":{\"at_us\":6021007,\"command\":\"ended\"},\"part\":\"read-1\"}\n",
            3006,
            formless,
        ),
        (
            "{\"page_look\":{\"at_us\":6020999,\"command\":\"ended\"}}\n",
            3006,
            "the part read-1: its look stands ahead of the part before it and its close reading",
        ),
        (
            "{\"page_look\":{\"at_us\":6021011,\"command\":\"ended\"}}\n",
            3008,
            "the part read-1: its begin stands ahead of its look",
        ),
    ] {
        assert!(quiet.contains(look));
        let changed = quiet.replacen(look, to, 1);
        assert_eq!(
            refusal(Which::Volume, &changed),
            (at, fault.to_owned()),
            "{to}"
        );
    }
}

/// A close reading that did not return was written the case's bound of a second or longer behind its
/// request, which stands at or behind its part's end, so that part ended a second or more below the last
/// microsecond a stamp holds. Behind the file's last part no stamp follows that a wait could be read from.
/// The fixture with both readings at every part, its part `write` moved to end at a given microsecond and
/// its last reading, at line 4,939, unanswered, is taken where that end stands 1,000,000 below the last
/// microsecond, the latest end behind which the case could write that state, and refused at the reading
/// where the end stands 999,999 below it. A reader that holds the wait at the next part alone takes both.
#[test]
fn an_unanswered_close_reading_stands_the_case_s_bound_below_the_last_microsecond() {
    let plain = samples(Which::Volume, 3);
    let opened = "{\"part\":\"write\",\"depth\":";
    let at = plain.lines().position(|line| line.starts_with(opened));
    let from = 1 + at.expect("the fixture holds the part write");
    // The part `write` ends at 10,021,040 in the fixture.
    let last = |end_us: u64| {
        let moved = shifted(&plain, from, end_us - 10_021_040);
        silent_from(&moved, 9, ("unanswered", LATE), &[])
    };
    let latest = u64::MAX - PAGE_BOUND_US;
    assert_eq!(latest, 18_446_744_073_708_551_615);
    let raw = read(Which::Volume, &last(latest)).unwrap();
    assert_eq!(raw.parts()[4].end_us(), latest);
    assert_eq!(raw.parts()[4].pages().unwrap().close, Err(LATE.to_owned()));
    let reason = "the close reading of the part write is unanswered behind the part's end at 18446744073708551616, and the raw volume case writes that state 1000000 or longer behind the reading's request, behind the last microsecond a stamp holds";
    assert_eq!(
        refusal(Which::Volume, &last(latest + 1)),
        (4939, reason.to_owned())
    );
}

/// A stamp is held against the one before it as its line is read, so a stamp out of its order is refused at
/// the line that holds it, also where the file ends inside its reading. The fixture with both readings at
/// every part is cut behind the counters of its last reading, at line 4,939. Where that reading is asked at
/// 10,021,039, ahead of its part's end at 10,021,040, the refusal names the stamp at line 4,939, the first
/// line out of order, where a reader that holds a reading's stamps behind its two lines of bins names the
/// missing line of bins, at line 4,940. Where the reading is asked behind the part's end, the first line the
/// cut file lacks is that line of bins.
///
/// A look's stamp is held at the look's own line as well. The file whose second reading, the open part's
/// close reading, did not return holds the look of `read-1` at line 3,008 and is cut behind that line. A
/// look at 6,020,999, ahead of the open part's end at 6,021,000, is refused there as out of its order, and
/// a look at 6,021,007, 7 microseconds behind that end, as too soon behind a reading that did not return,
/// where a reader that holds a look's stamp once the part's open reading is read names the missing
/// reading, at line 3,009, for both. A look a second behind the end stands in its order and waited out
/// the bound, so the first line that cut file lacks is that reading.
#[test]
fn a_stamp_out_of_its_order_is_refused_at_its_line_where_the_file_ends_inside_its_reading() {
    let held = paged(&samples(Which::Volume, 3));
    let last = page_lines("close", (10_021_041, 10_021_042, 10));
    let cut = |asked_us: u64| {
        let reading = page_lines("close", (asked_us, 10_021_042, 10));
        let counters = reading.lines().next().expect("a reading's counters");
        let cut = held.replacen(&last, &format!("{counters}\n"), 1);
        assert_eq!(cut.lines().count(), 4939);
        refusal(Which::Volume, &cut)
    };
    let early = "the part write: its close reading's request stands ahead of its end";
    assert_eq!(cut(10_021_039), (4939, early.to_owned()));
    let bins = "is no line page_read_latency of at most 64 bins behind a reading's counters";
    assert_eq!(cut(10_021_041), (4940, bins.to_owned()));
    let later = ["not ended", "ended", "ended", "ended"];
    let silent = silent_from(&samples(Which::Volume, 3), 1, ("unanswered", LATE), &later);
    let look = line(&silent, 3008);
    assert!(look.starts_with("{\"page_look\":{\"at_us\":6021007,"));
    let ahead: Vec<&str> = silent.lines().take(3007).collect();
    let looked = |at_us: u64| {
        let look = look.replacen("6021007", &at_us.to_string(), 1);
        refusal(Which::Volume, &format!("{}\n{look}\n", ahead.join("\n")))
    };
    let early =
        "the part read-1: its look stands ahead of the part before it and its close reading";
    assert_eq!(looked(6_020_999), (3008, early.to_owned()));
    let soon = "the part read-1: its look stands 7 microseconds behind the stamp ahead of a reading that did not return, and the raw volume case writes that state 1000000 or longer behind the reading's request";
    assert_eq!(looked(6_021_007), (3008, soon.to_owned()));
    let unread = "is no open reading of the statistics page of the part read-1, and the file holds both readings of every part";
    assert_eq!(looked(7_021_000), (3009, unread.to_owned()));
}

/// The driver numbers its readings upward, so a returned page's sequence number rises above that of the
/// returned page before it in the file. The fixture with both readings at every part numbers them 1 to 10:
/// its third reading, the open reading of `read-1` at line 3,010, stands behind the open part's close
/// reading under the number 2 and is refused at its line under that number again and under the falling
/// number 1, where a reader that holds a number to be no 0 alone takes both. A failed line holds no number
/// of its own, and the driver numbered its reading as well: with the sixth reading as one failed line, at
/// line 4,273, the seventh at line 4,274 is taken under its own number 7, refused under the fifth's number
/// 5, which a reader that begins again behind a failed line takes, and refused under the number 6, the
/// failed reading's own, which a reader that holds a page against the returned page before it alone takes.
#[test]
fn a_returned_page_s_sequence_number_rises_above_that_of_the_page_before_it() {
    let held = paged(&samples(Which::Volume, 3));
    let low = |at: &str, part: &str, sequence: u64, before: u64| {
        format!(
            "the {at} reading of the part {part} holds the sequence number {sequence}, which does not rise above the {before} of the returned page before it: the driver numbers its readings upward"
        )
    };
    let third = |sequence: u64| page_lines("open", (6_021_004, 6_021_005, sequence));
    for sequence in [2, 1] {
        let numbered = held.replacen(&third(3), &third(sequence), 1);
        assert_eq!(
            refusal(Which::Volume, &numbered),
            (3010, low("open", "read-1", sequence, 2))
        );
    }
    let status = "the page command completed with the status word 0x0004";
    let sixth = page_lines("close", (8_021_021, 8_021_022, 6));
    let failed = held.replacen(&sixth, &failed_line("close", "failed", status), 1);
    assert!(read(Which::Volume, &failed).is_ok());
    let seventh = |sequence: u64| page_lines("open", (8_021_024, 8_021_025, sequence));
    let again = failed.replacen(&seventh(7), &seventh(5), 1);
    assert_eq!(
        refusal(Which::Volume, &again),
        (4274, low("open", "write-1", 5, 5))
    );
    let own = failed.replacen(&seventh(7), &seventh(6), 1);
    let counted = "the open reading of the part write-1 holds the sequence number 6, which rises above the 5 of the returned page before it by no more than the count of the failed lines between the two, 1: the driver numbers a failed reading as well";
    assert_eq!(refusal(Which::Volume, &own), (4274, counted.to_owned()));
}
