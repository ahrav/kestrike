//! The fixture raw samples files of a small workload, made from its tape by this file's own reader, and the
//! cases of the reader: it takes the fixture files and refuses each file that differs from the tape, the
//! workload or the form in one place.

use super::{LINE_MAX_BYTES, Opened, Raw, Refused, Sample, Which};
use crate::measure::reader::{Value, parse};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::schedule::Schedule;

/// A workload of the kind's four classes whose open section holds 3,000 rows for its steady span: under seed 3,
/// 2,211 reads (472, 577, 690 and 472 by class) and 789 writes, so each p99 row counts 368 rows or more.
pub(crate) const WORKLOAD: &str = r#"{"kind":"io2","inputs":[],"sizes":{"object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"volume_gib":1,"population_objects":64,"keys":"uniform"},"rates":{"concurrency":4,"requests_per_second":500,"miss_share":0.25,"raw_flush":false},"durations":{"steady_s":6,"saturation_s":1,"restart_span_s":2,"refill_cap_s":1},"seeds":[3,5]}"#;
pub(crate) const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
pub(crate) const BEGIN_US: u64 = 1000;

pub(crate) fn workload() -> Workload {
    workload_for(1)
}

/// The fixture workload with its rate parts' span set to `saturation_s` seconds.
pub(crate) fn workload_for(saturation_s: u64) -> Workload {
    let text = WORKLOAD.replace(
        "\"saturation_s\":1",
        &format!("\"saturation_s\":{saturation_s}"),
    );
    Workload::read(text.as_bytes()).expect("the fixture workload reads")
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
    let workload = workload_for(saturation_s);
    let mut bytes = Vec::new();
    tape::write(&workload, seed, &mut bytes).expect("the fixture tape is written");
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
    taped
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
/// file gave which. Each rate part holds its rows at equal gaps over exactly one second: 250 at depth 1; at
/// depth 4 the volume holds 1,000 reads and 400 writes, the wire 500 hits and 800 fills.
pub(crate) fn samples(which: Which, seed: u64) -> String {
    samples_for(which, seed, 1)
}

/// [`samples`] for the workload whose rate parts span `saturation_s` seconds: each rate part holds the same
/// rows at equal gaps over exactly that span.
pub(crate) fn samples_for(which: Which, seed: u64, saturation_s: u64) -> String {
    let (workload, taped) = (workload_for(saturation_s), taped_for(seed, saturation_s));
    let [below, above] = which.ops();
    let facts = match which {
        Which::Volume => r#"{"sector_bytes":512,"transfer_bytes":262144,"large_commands":1}"#,
        Which::Wire => r#"{"data_datagrams":[2,2,30,1]}"#,
    };
    let mut text = format!(
        "{{\"raw\":\"{}\",\"kind\":\"io2\",\"seed\":{seed},\"workload_sha256\":\"{}\",\"built_from\":\"{COMMIT}\",\"facts\":{facts}}}\n",
        which.word(),
        workload.sha256()
    );
    let count = |above: bool, class: Option<usize>| {
        let counted =
            |row: &&(u64, bool, usize)| row.1 == above && class.is_none_or(|class| row.2 == class);
        taped.open.iter().filter(counted).count()
    };
    let (read_base, write_base, class_step, step) = match which {
        Which::Volume => (1000, 9000, 1000, 1),
        Which::Wire => (100, 5000, 2000, 2),
    };
    text.push_str(&format!(
        "{{\"part\":\"open\",\"depth\":0,\"begin_us\":{BEGIN_US}}}\n"
    ));
    let mut seen = [0usize; 5];
    for (offset, is_above, class) in &taped.open {
        let slot = if *is_above { 4 } else { *class };
        let latency = match is_above {
            true => write_base + step * spread(seen[slot], count(true, None)),
            false => {
                let j = spread(seen[slot], count(false, Some(*class)));
                read_base + class_step * *class as u64 + step * j
            }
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
    for (index, name) in which.parts().iter().enumerate().skip(1) {
        let (depth, section) = match index {
            1 => (1, &taped.saturation),
            2 => (4, &taped.saturation),
            3 => (1, &taped.load),
            _ => (4, &taped.load),
        };
        let (begin_us, op) = (end_us + 10, if index < 3 { below } else { above });
        let gap = saturation_s * 1_000_000 / rows[index - 1];
        text.push_str(&format!(
            "{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":{begin_us}}}\n"
        ));
        for k in 0..rows[index - 1] {
            let (start, class) = (begin_us + k * gap, section[k as usize % section.len()]);
            text.push_str(&format!(
                "[{start},{start},{},\"{op}\",{class},\"ok\"]\n",
                start + gap / 2
            ));
        }
        end_us = begin_us + saturation_s * 1_000_000;
        text.push_str(&format!("{{\"part\":\"{name}\",\"end_us\":{end_us}}}\n"));
    }
    text
}

/// The volume's fixture file of seed 3 with `extra` rows more in its last part, each started a microsecond
/// ahead of the end of the part's second and ended `lasting_us` behind its start, and the part closed at
/// `end_us`: a part that drains behind its span.
pub(crate) fn drained(extra: usize, lasting_us: u64, end_us: u64) -> String {
    let text = samples(Which::Volume, 3);
    let closing = "{\"part\":\"write\",\"end_us\":10021040}\n";
    let mut text = text
        .strip_suffix(closing)
        .expect("the last part's closing line")
        .to_owned();
    let load = taped(3).load;
    for k in 0..extra {
        let class = load[(400 + k) % load.len()];
        let ended = 10_021_039 + lasting_us;
        text.push_str(&format!(
            "[10021039,10021039,{ended},\"write\",{class},\"ok\"]\n"
        ));
    }
    text.push_str(&format!("{{\"part\":\"write\",\"end_us\":{end_us}}}\n"));
    text
}

pub(crate) fn read(which: Which, text: &str) -> Result<Raw, Refused> {
    read_for(which, text, &workload())
}

/// Reads `text` as a file of `which` for `workload`.
pub(crate) fn read_for(which: Which, text: &str, workload: &Workload) -> Result<Raw, Refused> {
    let opened = Opened::open(which, text.as_bytes(), workload)?;
    let schedule =
        Schedule::of(workload, opened.seed()).expect("a header's seed is the workload's");
    opened.read(workload, &schedule)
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

/// The reader takes both fixture files of either seed: five parts at the depths 0, 1, 4, 1 and 4, the open part
/// with the tape's 3,000 rows, each row's latency counted from its intended send.
#[test]
fn the_reader_takes_the_fixture_files_of_the_tape() {
    for (which, rows) in [
        (Which::Volume, [3000, 250, 1000, 250, 400]),
        (Which::Wire, [3000, 250, 500, 250, 800]),
    ] {
        let raw = read(which, &samples(which, 3)).unwrap();
        assert_eq!(raw.which, which);
        assert_eq!(raw.header, samples(which, 3).lines().next().unwrap());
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
            latency_us: latency as u32,
            class: 1,
            above: false,
            ok: true,
        };
        assert_eq!(open[0], expected, "1000 + 1000 * 1, and 100 + 2000 * 1");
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
        let [below, above] = which.ops();
        let moved = changed(&text, 3, |line| with_member(line, 0, "1001"));
        assert_eq!(
            refusal(which, &moved),
            (3, "is intended at 1001, and the tape gives 1000".to_owned())
        );
        let other = changed(&text, 3, |line| {
            with_member(line, 3, &format!("\"{above}\""))
        });
        let reason = format!("holds the operation {above:?}, and the tape gives {below:?}");
        assert_eq!(refusal(which, &other), (3, reason));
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
        let last = which.parts()[4];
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
            header("\"sector_bytes\":512", "\"sector_bytes\":1000"),
            "states a block of 1000 bytes",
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
            header("\"large_commands\":1", "\"large_commands\":2"),
            "states 2 commands for the longest object, and the derivation gives 1",
        ),
        (
            header(",\"facts\"", ",\"run\":1,\"facts\""),
            "is no header of a raw samples file",
        ),
    ];
    for ((line, reason), expected) in reasons {
        assert_eq!((line, reason.as_str()), (1, expected));
    }
    let wire = samples(Which::Wire, 3);
    let counts = changed(&wire, 1, |line| {
        Some(line.replace("[2,2,30,1]", "[2,2,29,1]"))
    });
    let reason = "states the DATA datagrams [2, 2, 29, 1], and the derivation gives [2, 2, 30, 1]";
    assert_eq!(refusal(Which::Wire, &counts), (1, reason.to_owned()));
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
            part(3, "[1000,1002,3000", "[1000,1002,4294968296"),
            3,
            "lasts longer than u32 microseconds",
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
    let padded = |bytes: usize| {
        changed(&volume, 3, |line| {
            Some(format!("{line}{}", " ".repeat(bytes - line.len())))
        })
    };
    assert_eq!(
        refusal(Which::Volume, &padded(LINE_MAX_BYTES + 1)),
        (3, format!("holds more than {LINE_MAX_BYTES} bytes")),
        "a line of 4,097 bytes ahead of its line feed"
    );
    let whole = read(Which::Volume, &padded(LINE_MAX_BYTES));
    assert!(whole.is_ok(), "a line of 4,096 bytes is read: {whole:?}");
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
/// and refused at their last row under one of 2,999, and a rate part of 3,001 rows is refused under 3,000.
#[test]
fn a_part_of_more_rows_than_the_limit_is_refused_at_the_row_above_it() {
    let workload = workload();
    let within = |which: Which, text: &str, cap: u64| {
        let opened = Opened::open(which, text.as_bytes(), &workload).unwrap();
        assert_eq!((opened.seed(), opened.commit()), (3, COMMIT));
        let schedule = Schedule::of(&workload, opened.seed()).unwrap();
        opened.read_within(&workload, &schedule, cap)
    };
    let wire = samples(Which::Wire, 3);
    assert!(within(Which::Wire, &wire, 3000).is_ok());
    let refused = within(Which::Wire, &wire, 2999).unwrap_err();
    assert_eq!(
        (refused.line, refused.reason.as_str()),
        (3002, "the part open holds more than 2999 rows")
    );
    let long = drained(2601, 1, 10_021_040);
    assert!(within(Which::Volume, &long, 3001).is_ok());
    let refused = within(Which::Volume, &long, 3000).unwrap_err();
    assert_eq!(
        (refused.line, refused.reason.as_str()),
        (4510 + 3001, "the part write holds more than 3000 rows")
    );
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
        let name = which.parts()[1];
        assert!(text.lines().nth(3254).unwrap().contains("8021010"));
        let short = changed(&text, 3255, |line| Some(line.replace("8021010", "8021009")));
        let refused = read_for(which, &short, &two).unwrap_err();
        let reason = format!("the part {name} spans less than saturation_s");
        assert_eq!((refused.line, refused.reason), (3255, reason));
        let single = read_for(which, &samples(which, 3), &two).unwrap_err();
        assert_eq!(single.reason, "names another workload file's digest");
        let name = which.parts()[2];
        let shallow = changed(&text, 3256, |line| {
            Some(line.replace("\"depth\":4", "\"depth\":3"))
        });
        let refused = read_for(which, &shallow, &two).unwrap_err();
        let reason = format!("gives the part {name} the depth 3, and the workload gives 4");
        assert_eq!((refused.line, refused.reason), (3256, reason));
    }
}

/// The header of a workload whose object is too long to round to the device's block or to count in datagrams is
/// refused with a sentence, as the two cases refuse such a plan.
#[test]
fn a_workload_with_an_object_too_long_to_round_is_refused() {
    let text = WORKLOAD.replace("241011", "18446744073709551615");
    let huge = Workload::read(text.as_bytes()).expect("the workload reader admits the object");
    let header = format!(
        "{{\"raw\":\"volume\",\"kind\":\"io2\",\"seed\":3,\"workload_sha256\":\"{}\",\"built_from\":\"{COMMIT}\",\"facts\":{{\"sector_bytes\":512,\"transfer_bytes\":262144,\"large_commands\":1}}}}\n",
        huge.sha256()
    );
    let wire = header
        .replace("\"raw\":\"volume\"", "\"raw\":\"wire\"")
        .replace(
            "{\"sector_bytes\":512,\"transfer_bytes\":262144,\"large_commands\":1}",
            "{\"data_datagrams\":[2,2,30,1]}",
        );
    for (which, header) in [(Which::Volume, header), (Which::Wire, wire)] {
        let refused = Opened::open(which, header.as_bytes(), &huge).err();
        let refused = refused.expect("the header is refused");
        assert_eq!(
            (refused.line, refused.reason.as_str()),
            (1, "belongs to a workload with an object too long to round")
        );
    }
}
