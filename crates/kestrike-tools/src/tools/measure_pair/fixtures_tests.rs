//! The fixtures of the tool's cases: a small workload file of the kind `io2-served`, a samples file in
//! the hit gate's form and one in the driver's form made from the workload's tape, each as the
//! file's lines so that a case changes one point of it, a scratch directory for a case's
//! files, and the readers of the record the command writes.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ffi::OsString;
use std::fmt::Display;
use std::fs;
use std::io;
use std::ops::Range;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::command::{Ended, observed};
use crate::hit_gate;
use crate::json::{self, Value};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;

pub(crate) const SEED: u64 = 1;

/// The flag of the client class's sustained rate.
pub(crate) const SUSTAINED: &str = "--sustained-bits-per-second";

/// The sustained rate that the order of a fixture's run states, in bits a second, which
/// [`Desk`] gives the command where a case names none: far above the rate of every closed loop
/// of a fixture file and of each tenth of one, so no line of a fixture file stands above its
/// cap.
pub(crate) const WIDE: &str = "1000000000000";

/// The client class's sustained rate that the kind's order states, in bits a second.
pub(crate) const CLASS: &str = "3750000000";

/// 400 requests a second for 8 seconds, a quarter of them misses, over 64 keys of the kind's
/// four classes, with 4 requests in flight in a closed loop.
pub(crate) const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {"object_bytes": [8192, 15743, 241011, 8076], "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1], "large_object_bytes": 241011, "volume_gib": 1,
  "population_objects": 64, "keys": "uniform"},
 "rates": {"concurrency": 4, "requests_per_second": 400, "miss_share": 0.25, "raw_flush": false},
 "durations": {"steady_s": 8, "saturation_s": 1, "restart_span_s": 8, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

pub(crate) fn workload() -> Workload {
    Workload::read(WORKLOAD.as_bytes()).expect("the fixture workload reads")
}

/// The command's ending on the words `args`, without the observation it prints behind it.
pub(crate) fn ended(args: &[OsString]) -> Ended {
    observed(args).0
}

/// The text of a file whose lines are `lines`.
pub(crate) fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// `line` with `change` applied to the whole number behind its first `"key":`.
pub(crate) fn counted(line: &str, key: &str, change: impl Fn(u64) -> u64) -> String {
    let key = format!("\"{key}\":");
    let at = line.find(&key).expect("the line holds the key") + key.len();
    let end = line[at..].find(|c: char| !c.is_ascii_digit());
    let end = at + end.expect("a byte ends the number");
    let number: u64 = line[at..end].parse().expect("a whole number");
    format!("{}{}{}", &line[..at], change(number), &line[end..])
}

/// The lines of a driver's file with the hit at `at` as a GET that ended in an error, and the
/// closing line's `hits` and `compared_bytes` less that hit.
pub(crate) fn errored(lines: &[String], at: usize) -> Vec<String> {
    let mut lines = lines.to_vec();
    let compared: u64 = member(&lines[at], 7).parse().expect("a hit's compared");
    lines[at] = with(&with(&lines[at], 6, "\"error\""), 7, "null");
    let last = lines.len() - 1;
    let closing = counted(&lines[last], "hits", |hits| hits - 1);
    lines[last] = counted(&closing, "compared_bytes", |bytes| bytes - compared);
    lines
}

/// The member `at` of the row `line`.
pub(crate) fn member(line: &str, at: usize) -> &str {
    let members = line.trim_matches(['[', ']']).split(',');
    members.clone().nth(at).expect("the row holds the member")
}

/// The whole number that is the member `at` of the row `line`.
pub(crate) fn number(line: &str, at: usize) -> u64 {
    member(line, at).parse().expect("the member is a number")
}

/// The ascending latencies, the member `end` less the intended send, of the rows of `lines`
/// that hold `mark`.
pub(crate) fn latencies(lines: &[String], end: usize, mark: &str) -> Vec<u64> {
    let marked = lines.iter().filter(|line| line.contains(mark));
    let mut sorted: Vec<u64> = marked
        .map(|line| number(line, end) - number(line, 0))
        .collect();
    sorted.sort_unstable();
    sorted
}

/// The largest count of the rows `lines` in flight at one instant, each from its member
/// `start` to its member `end`: a row is in flight from that start to the instant before its
/// end, and the count is the most rows that hold some row's start.
pub(crate) fn flying(lines: &[String], start: usize, end: usize) -> usize {
    let flights: Vec<(u64, u64)> = lines
        .iter()
        .map(|line| (number(line, start), number(line, end)))
        .collect();
    let held = |at: u64| {
        let over = flights.iter();
        over.filter(|(start, end)| (*start..*end).contains(&at))
            .count()
    };
    let most = flights.iter().map(|(start, _)| held(*start)).max();
    most.expect("a row")
}

/// The row `line` with `value` as its member `at`.
pub(crate) fn with(line: &str, at: usize, value: impl Display) -> String {
    let mut members: Vec<String> = line
        .trim_matches(['[', ']'])
        .split(',')
        .map(str::to_owned)
        .collect();
    members[at] = value.to_string();
    format!("[{}]", members.join(","))
}

/// The digest that the driver's fixture states for each of its four digests of the patch set.
pub(crate) const PATCH_SET: &str =
    "c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4";

/// The text of a header's `patches` whose client's and owner's pair each state [`PATCH_SET`]
/// for the install and for the commit.
pub(crate) fn patches() -> String {
    let pair = format!("{{\"install\":\"{PATCH_SET}\",\"commit\":\"{PATCH_SET}\"}}");
    format!("{{\"client\":{pair},\"owner\":{pair}}}")
}

/// `lines`, the lines of a driver's file, with each row's `order` and `in_flight` as a client
/// gives them that admits the rows of a phase by their starts, an earlier row first at one
/// start, and holds a request from its start to the instant before its end. `order` counts the
/// calls admitted ahead of the row through the file, one read-back behind the steady phase for
/// each of its acknowledged fills among them. `in_flight` is one more than the count of the
/// phase's rows admitted ahead of the row that end behind its start, which is the count that
/// the phase's stamps force at the row's admission, so a phase's greatest `in_flight` is the
/// least count in flight that its stamps force. A case that moves a row's start or its end
/// numbers the file's rows again through this function.
pub(crate) fn admitted(lines: &[String]) -> Vec<String> {
    let mut lines = lines.to_vec();
    let mut order = 0u64;
    for name in ["load", "steady", "saturation"] {
        let stamped = |at: usize| (number(&lines[at], 1), number(&lines[at], 2), at);
        let mut placed: Vec<(u64, u64, usize)> = rows(&lines, name).map(stamped).collect();
        placed.sort_by_key(|(start, ..)| *start);
        let mut ends: BinaryHeap<Reverse<u64>> = BinaryHeap::new();
        for (start, end, at) in placed {
            while ends.peek().is_some_and(|Reverse(end)| *end <= start) {
                ends.pop();
            }
            lines[at] = with(&with(&lines[at], 10, order), 11, ends.len() + 1);
            ends.push(Reverse(end));
            order += 1;
        }
        let read_back = |line: &&String| line.contains("\"fill\"") && line.contains("\"acked\"");
        if name == "steady" {
            let steady = lines[rows(&lines, name)].iter();
            order += steady.filter(read_back).count() as u64;
        }
    }
    lines
}

/// The places of the rows of the phase `name` among the lines of a driver's file.
pub(crate) fn rows(lines: &[String], name: &str) -> Range<usize> {
    let edge = |edge: &str| {
        let opening = format!("{{\"phase\":\"{name}\",\"{edge}_us\":");
        let found = lines.iter().position(|line| line.starts_with(&opening));
        found.expect("the phase line stands")
    };
    edge("begin") + 1..edge("end")
}

/// A scratch directory that holds [`WORKLOAD`] as `workload.json` beside a case's other files.
pub(crate) struct Desk(Scratch);

impl Desk {
    pub(crate) fn new() -> Desk {
        let desk = Desk(Scratch::new("measure-pair"));
        desk.put("workload.json", WORKLOAD);
        desk
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.0.0.join(name)
    }

    /// Writes the fixture file `name`, and panics ahead of the write where the test process's
    /// soft file size limit is below its length: a write past the limit would end the whole
    /// test executable by SIGXFSZ in the place of failing the one case.
    pub(crate) fn put(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        crate::fixtures::fits(text.len()).expect("the soft RLIMIT_FSIZE admits the fixture file");
        Self::set(&path, text.as_bytes());
        path
    }

    /// Writes the fixture file at `path` and gives it the mode 0600: its owner reads it, and
    /// writes it once more where a case writes a fixture of one name again, whatever mask the
    /// test process was started under.
    fn set(path: &Path, bytes: &[u8]) {
        fs::write(path, bytes).expect("the fixture file is written");
        let owner = fs::Permissions::from_mode(0o600);
        fs::set_permissions(path, owner).expect("the fixture file takes its mode");
    }

    /// The tool's ending on `samples` as its samples file, with `more` as the words behind the
    /// two files'.
    pub(crate) fn lines(&self, samples: &[String], more: &[&str]) -> Ended {
        self.file(&text(samples), more)
    }

    /// The tool's ending on a samples file of the text `samples`, with `more` as the words
    /// behind the two files'.
    pub(crate) fn file(&self, samples: &str, more: &[&str]) -> Ended {
        self.bytes(samples.as_bytes(), more)
    }

    /// The tool's ending on a samples file of the bytes `samples`, which need be no UTF-8, with
    /// `more` as the words behind the two files'. Where `more` names no sustained rate the
    /// command is given [`WIDE`], behind the words of `more`.
    pub(crate) fn bytes(&self, samples: &[u8], more: &[&str]) -> Ended {
        let mut words = more.to_vec();
        if !more.contains(&SUSTAINED) {
            words.extend([SUSTAINED, WIDE]);
        }
        self.given(samples, &words)
    }

    /// The tool's ending on a samples file of the bytes `samples` with exactly `words` behind
    /// the two files' words.
    pub(crate) fn given(&self, samples: &[u8], words: &[&str]) -> Ended {
        ended(&self.words(samples, words))
    }

    /// The tool's ending on `samples` as its samples file and, apart from it, the lines of the
    /// observation it prints behind that ending's own on standard error. The command is given
    /// [`WIDE`] as the sustained rate.
    pub(crate) fn observed(&self, samples: &[String]) -> (Ended, Vec<String>) {
        observed(&self.words(text(samples).as_bytes(), &[SUSTAINED, WIDE]))
    }

    /// The tool's words for a samples file of the bytes `samples`, which this writes, with
    /// `more` behind the two files'. It panics ahead of the write as [`Desk::put`] does.
    fn words(&self, samples: &[u8], more: &[&str]) -> Vec<OsString> {
        let path = self.path("samples.jsonl");
        crate::fixtures::fits(samples.len()).expect("the soft RLIMIT_FSIZE admits the samples");
        Self::set(&path, samples);
        let samples = path;
        let mut args: Vec<OsString> = vec!["lines".into(), "--workload".into()];
        args.extend([
            self.path("workload.json").into(),
            "--samples".into(),
            samples.into(),
        ]);
        args.extend(more.iter().map(OsString::from));
        args
    }

    /// Holds that the command, given the bytes `samples` it refused with the ending `refused`,
    /// ends the same way with `--record` and leaves no entry at the record's path, read with
    /// no link followed: a refused input creates no record.
    pub(crate) fn unrecorded(&self, samples: &str, refused: &Ended) {
        let record = self.path("unrecorded.json");
        let words = ["--record", record.to_str().expect("UTF-8")];
        assert_eq!(&self.file(samples, &words), refused, "with --record");
        let entry = fs::symlink_metadata(&record).expect_err("a refused input creates no record");
        assert_eq!(entry.kind(), io::ErrorKind::NotFound, "{entry}");
    }
}

/// The command's ending on the samples file `lines` with `--record` at the name `name` of
/// `desk`, which is exit 0, and the record it wrote there, one JSON object that holds no key
/// twice. The record's entry
/// holds no permission bit outside 0644: the open asks for that mode and the umask takes from it.
pub(crate) fn recorded(desk: &Desk, lines: &[String], name: &str) -> (Ended, Value) {
    let path = desk.path(name);
    let ended = desk.lines(lines, &["--record", path.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let mode = fs::metadata(&path).expect("the record's entry");
    let mode = mode.permissions().mode() & 0o7777;
    assert_eq!(mode & !0o644, 0, "the record's mode {mode:o}");
    let record = fs::read_to_string(&path).expect("the record stands");
    let record = json::parse_unique(&record).expect("the record is JSON with no key twice");
    (ended, record)
}

/// The member of `value` that the keys of `path` lead to, as one line of JSON.
pub(crate) fn held(value: &Value, path: &[&str]) -> String {
    let member = path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object.get(key).expect("the record holds the member"),
        other => panic!("{other:?} holds no member {key}"),
    });
    json::line(member)
}

/// The lines of a samples file in the hit gate's form for [`WORKLOAD`] and [`SEED`].
pub(crate) fn gate() -> Vec<String> {
    gate_of(&workload(), SEED)
}

/// The lines of a samples file in the hit gate's form for `workload` and `seed`, as the cell's
/// loop writes one: the header, with the workload's sizes and weights and its members in the
/// cell's order, then one GET a request, intended on the fixed-interval schedule of the
/// workload's rate. One GET in each full thousand of requests ends with another outcome, a
/// miss, a refusal and an error where the rate is [`WORKLOAD`]'s, none of them of the large
/// record where the workload draws another as well, and the others are hits.
///
/// The loop passes every 3 microseconds from the first intended send, and each first attempt
/// and each admission of the file is a pass. A GET is first tried at the first pass at or
/// behind its intended send, up to 2 microseconds behind it, and admitted in request order at
/// the first pass from then on at which one of the header's two slots is free, the first GET
/// in the pass that first tries it. Its answer is whole 300 to 6,300 microseconds behind its
/// admission. The turn of the first pass at or behind that instant decides the GET, and the
/// GET's slot is free from the next pass on. A turn ends 2 microseconds behind its pass, and
/// the turn of every fourth pass 3 microseconds behind it, at the reading of the next pass:
/// one turn gives one end to the GETs it decides, and a GET that waits for a slot freed by
/// such a turn is admitted at the end of the GET that held it. So at [`WORKLOAD`]'s rate runs
/// of long GETs fill both slots and the GETs behind them wait for one.
pub(crate) fn gate_of(workload: &Workload, seed: u64) -> Vec<String> {
    let rate = workload.requests_per_second();
    let requests = rate * workload.steady_s();
    let sizes = workload.object_bytes().iter();
    let records: Vec<String> = sizes
        .zip(workload.metadata_bytes())
        .map(|(body, metadata)| format!("[{body},{metadata}]"))
        .collect();
    let weights: Vec<String> = workload.weights().iter().map(u64::to_string).collect();
    let (records, weights) = (records.join(","), weights.join(","));
    let mut lines = vec![format!(
        "{{\"previous\":\"none\",\"rate\":{rate},\"records\":[{records}],\
         \"requests\":{requests},\"seed\":{seed},\"slots\":2,\"source\":0,\
         \"started_unix_ms\":1700000000000,\"weights\":[{weights}],\"workload\":\"request-weighted\"}}"
    )];
    let first = 5_000_000u64;
    let pass = |at: u64| first + (at - first).next_multiple_of(3);
    let mut free = [first; 2];
    let large = workload.large_object_bytes();
    let large = workload
        .object_bytes()
        .iter()
        .position(|size| *size == large);
    let several = workload.weights().iter().filter(|weight| **weight > 0);
    let several = several.count() > 1;
    let (mut owed, mut placed) = (0u64, 0usize);
    for i in 0..requests {
        let intended = first + i * 1_000_000 / rate;
        let attempted = pass(intended);
        let slot = usize::from(free[1] < free[0]);
        let admitted = attempted.max(free[slot]);
        let decided = pass(admitted + 300 + (i * 7919 % 4001) * 3 / 2);
        let end = decided
            + if ((decided - first) / 3).is_multiple_of(4) {
                3
            } else {
                2
            };
        free[slot] = decided + 3;
        let record = hit_gate::draw(seed, i, workload.weights()).expect("the weights sum above 0");
        if i % 1000 == 7 && i / 1000 < requests / 1000 {
            owed += 1;
        }
        let stratum = if owed > 0 && !(several && Some(record) == large) {
            owed -= 1;
            placed += 1;
            ["miss", "refused", "error"][(placed - 1) % 3]
        } else {
            "hit"
        };
        lines.push(format!(
            "[{intended},{attempted},{admitted},{end},{record},\"{stratum}\",0]"
        ));
    }
    lines
}

/// The lines of a driver's samples file for [`WORKLOAD`] and [`SEED`]: [`driver_of`] that seed.
pub(crate) fn driver() -> Vec<String> {
    driver_of(SEED)
}

/// The lines of a driver's samples file for [`WORKLOAD`] and `seed`, made from the workload's
/// tape, as a driver built without debug assertions writes one whose caller states one digest
/// of the patch set for the client and the owner alike, so its lines carry no mark: each load
/// fill acknowledged,
/// four in flight; each steady GET of a key of the population
/// a hit and every other one a miss with its acknowledged fill behind it, no two steady GETs of
/// one latency; and 392 saturation hits, four in flight, that end inside a phase of exactly
/// `saturation_s`.
///
/// Both closed phases hold the workload's concurrency of 4 by their mean count in flight, at or
/// above the 3.8 a throughput line asks. The load holds four fills in flight from its begin to
/// its end: the first four start at the begin and end 40, 50, 60 and 70 microseconds behind it,
/// and fill `i` from the fifth on starts `10 * i` microseconds behind the begin, where fill
/// `i - 4` ends. Each such fill lasts 40 microseconds, but the last four, which end together
/// where the phase closes, a mean of 4. A saturation GET starts
/// 2,500 microseconds behind the GET before it and lasts 9,900, 100 short of the start of the
/// fourth behind it: 392 GETs of 9,900 microseconds over one second, a mean of 3.88.
///
/// Each row's `order` and `in_flight` are [`admitted`]'s, and no row states an instant of the
/// engine's admission. Each phase line states what [`BOUNDS`] gives its bound, and the
/// read-back's two lines stand at the steady phase's end.
pub(crate) fn driver_of(seed: u64) -> Vec<String> {
    driver_for(&workload(), seed)
}

/// What the client of [`driver_of`] counted at each of the eight bounds of its file, in the
/// file's order, the two of the load, of the steady phase, of the read-back and of the
/// saturation: the six counts of its port, and its counter of GET retries. Over the load the
/// port's second count rises by 7, over the steady phase its sixth by 2 and the retries by 3,
/// and over the saturation its first by 3 and the retries by 2; no count moves between two
/// phases.
pub(crate) const BOUNDS: [([u64; 6], u64); 8] = [
    ([0, 0, 0, 0, 0, 0], 0),
    ([0, 7, 0, 0, 0, 0], 0),
    ([0, 7, 0, 0, 0, 0], 0),
    ([0, 7, 0, 0, 0, 2], 3),
    ([0, 7, 0, 0, 0, 2], 3),
    ([0, 7, 0, 0, 0, 2], 3),
    ([0, 7, 0, 0, 0, 2], 3),
    ([3, 7, 0, 0, 0, 2], 5),
];

/// The phase line of the section `name` at its bound `edge`, `begin` or `end`, with the stamp
/// `at` and what [`BOUNDS`] gives that bound: the port's six counts, as the client's own
/// counters its GET retries and one counter that stands at 0, and as the count of the poll's
/// turns a thousand for each bound ahead of this one.
pub(crate) fn bound(name: &str, edge: &str, at: u64) -> String {
    let sections = ["load", "steady", "read_back", "saturation"];
    let section = sections.iter().position(|section| *section == name);
    let place = 2 * section.expect("a section of the file") + usize::from(edge == "end");
    let (port, retries) = BOUNDS[place];
    let port = port.map(|count| count.to_string()).join(",");
    let turns = 1_000 * place;
    format!(
        "{{\"phase\":\"{name}\",\"{edge}_us\":{at},\"counters\":[{port}],\
         \"handle_counters\":{{\"fetch.get_retries\":{retries},\"refusals.no_session\":0}},\
         \"poll_turns\":{turns}}}"
    )
}

/// The notes on the client's GET retries that the command gives beside the latency lines of the
/// rows `printed`, in the rows' order, from a file whose steady phase states `rise` as the
/// rise of that counter: `is N` for a count, and `is unknown`.
pub(crate) fn retried(printed: &[&str], rise: &str) -> Vec<String> {
    let latency = [
        "hit-latency-p50",
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
    ];
    let printed = latency.iter().filter(|row| printed.contains(row));
    let note = |row: &&str| {
        format!(
            "measure-pair: {row}: phase steady: the rise of the client's fetch.get_retries {rise}"
        )
    };
    printed.map(note).collect()
}

/// The notes of `ended`, the command's ending on a file of [`driver_of`] or one made from it,
/// ahead of its notes on the client's GET retries. Those stand last and are held here: one for
/// each latency line that `ended` prints, in the rows' order, each with the rise of 3 that
/// [`BOUNDS`] states over the steady phase.
pub(crate) fn uncounted(lines: &[String]) -> String {
    let population = workload().population_objects();
    let rows = lines.iter().filter(|line| line.starts_with('['));
    let others = rows.filter(|line| !line.contains("\"hit\"") && !line.contains("\"acked\""));
    let (mut planned, mut refused, mut failed) = (0, 0, 0);
    for line in others {
        let driven = line.matches(',').count() == 12;
        if line.contains("\"refused\"") {
            refused += 1;
        } else if driven && line.contains("\"miss\"") && number(line, 4) >= population {
            planned += 1;
        } else {
            failed += 1;
        }
    }
    format!(
        "measure-pair: {} samples are neither a hit nor an acknowledged fill and count for no \
         measure: {planned} planned misses, {refused} refused, {failed} failed",
        planned + refused + failed
    )
}

pub(crate) fn noted(ended: &Ended) -> Vec<String> {
    let printed = |row: &str| {
        ended
            .out
            .contains(&format!("\"target\": \"io2-served.{row}\", "))
    };
    let rows = [
        "hit-latency-p50",
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
    ];
    let rows: Vec<&str> = rows.into_iter().filter(|row| printed(row)).collect();
    let retries = retried(&rows, "is 3");
    let others = ended.err.len().checked_sub(retries.len());
    let others = others.expect("a note on the retries for each latency line");
    assert_eq!(ended.err[others..], retries, "{:?}", ended.err);
    ended.err[..others].to_vec()
}

/// The stamp of a phase line: the whole number behind its `begin_us` or its `end_us`.
pub(crate) fn stamp(line: &str) -> u64 {
    let (_, stamp) = line.split_once("_us\":").expect("a phase line");
    let end = stamp.find(|c: char| !c.is_ascii_digit());
    let stamp = &stamp[..end.expect("a byte ends the stamp")];
    stamp.parse().expect("a whole number")
}

/// `lines`, the lines of a driver's file, in the earlier form of the file: each phase line
/// with its stamp alone, and no line of the read-back.
pub(crate) fn earlier(lines: &[String]) -> Vec<String> {
    let kept = lines
        .iter()
        .filter(|line| !line.starts_with("{\"phase\":\"read_back\""));
    let bare = |line: &String| match line.split_once(",\"counters\":") {
        Some((stamped, _)) if line.starts_with("{\"phase\":") => format!("{stamped}}}"),
        _ => line.clone(),
    };
    kept.map(bare).collect()
}

/// The lines of [`driver_of`] for `workload`, a workload file of [`WORKLOAD`]'s rates, spans
/// and population, and `seed`; the header names the workload's kind and digest.
pub(crate) fn driver_for(workload: &Workload, seed: u64) -> Vec<String> {
    let mut tape_text = Vec::new();
    tape::write(workload, seed, &mut tape_text).expect("the tape is written");
    let tape_text = String::from_utf8(tape_text).expect("the tape is UTF-8");
    let mut sections: Vec<Vec<(u64, u64, usize)>> = Vec::new();
    for line in tape_text.lines().skip(1) {
        if line.starts_with('{') {
            sections.push(Vec::new());
            continue;
        }
        let number = |at: usize| member(line, at).parse::<u64>().unwrap_or(0);
        let step = (number(0), number(2), number(3) as usize);
        sections.last_mut().expect("a section opens").push(step);
    }
    let (body, metadata) = (workload.object_bytes(), workload.metadata_bytes());
    let row = |times: [u64; 4], op: &str, key: u64, class: usize, outcome: &str| {
        let [intended, attempted, start, end] = times;
        let compared = match outcome {
            "hit" => (body[class] + metadata[class]).to_string(),
            _ => "null".to_owned(),
        };
        let bytes = body[class];
        format!(
            "[{intended},{start},{end},\"{op}\",{key},{bytes},\"{outcome}\",{compared},{attempted},0,0,1,null]"
        )
    };
    let phase = bound;
    let (kind, digest) = (workload.kind(), workload.sha256());
    let patches = patches();
    let mut lines = vec![format!(
        "{{\"form\":2,\"kind\":\"{kind}\",\"seed\":{seed},\"workload_sha256\":\"{digest}\",\
         \"run\":\"fixture\",\"members\":{{}},\"zero_unix_us\":1700000000000000,\
         \"patches\":{patches},\"debug_assertions\":false}}"
    )];
    let (mut hits, mut compared, mut fills, mut read_back) = (0u64, 0u64, 0u64, 0u64);

    lines.push(phase("load", "begin", 0));
    let loaded = sections[0].len() as u64;
    let closes = (loaded - 1) * 10 + 40;
    for (i, (_, key, class)) in (0u64..).zip(&sections[0]) {
        let start = if i < 4 { 0 } else { i * 10 };
        let end = if i + 4 < loaded { i * 10 + 40 } else { closes };
        lines.push(row(
            [start, start, start, end],
            "fill",
            *key,
            *class,
            "acked",
        ));
        fills += 1;
    }
    lines.push(phase("load", "end", closes));

    let begin = 10_000;
    lines.push(phase("steady", "begin", begin));
    let planned = (workload.requests_per_second() * workload.steady_s()) as usize;
    for (i, (offset, key, class)) in (0u64..).zip(&sections[1][..planned]) {
        let intended = begin + offset;
        let (attempted, start) = (intended + i % 3, intended + i % 3 + i % 2);
        let end = start + 200 + 4 * (i * 7919 % 4001);
        if *key < workload.population_objects() {
            lines.push(row(
                [intended, attempted, start, end],
                "get",
                *key,
                *class,
                "hit",
            ));
            hits += 1;
            compared += body[*class] + metadata[*class];
            continue;
        }
        lines.push(row(
            [intended, attempted, start, end],
            "get",
            *key,
            *class,
            "miss",
        ));
        let acked = end + 400 + i * 104_729 % 2003;
        lines.push(row(
            [intended, end, end, acked],
            "fill",
            *key,
            *class,
            "acked",
        ));
        fills += 1;
        read_back += 1;
    }
    let begin = begin + workload.steady_s() * 1_000_000 + 50_000;
    lines.push(phase("steady", "end", begin));
    lines.push(phase("read_back", "begin", begin));
    lines.push(phase("read_back", "end", begin));

    lines.push(phase("saturation", "begin", begin));
    for (j, (_, key, class)) in (0u64..392).zip(sections[2].iter().cycle()) {
        let start = begin + j * 2_500;
        lines.push(row(
            [start, start, start, start + 9_900],
            "get",
            *key,
            *class,
            "hit",
        ));
        hits += 1;
        compared += body[*class] + metadata[*class];
    }
    let end = begin + workload.saturation_s() * 1_000_000;
    lines.push(phase("saturation", "end", end));
    lines.push(format!(
        "{{\"closed\":{{\"hits\":{hits},\"compared_bytes\":{compared},\"fills\":{fills},\
         \"read_back\":{read_back}}}}}"
    ));
    admitted(&lines)
}
