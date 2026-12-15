//! What the driver's cases share: a small workload of kind `io2` with its tape and its plan, a rig
//! around the stand-in that plants one fault and records what the driver asked of the client, and a
//! reader of the samples file the driver wrote.
//!
//! A case reads the tape's rows and the samples file through the repository's JSON reader and
//! computes a key's content with a second copy of the rule, so its expected values come from code
//! apart from the driver's own files.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::{Admission, Client, Decided, Decision, Plan, StandIn, Stop, TURN_US, Tape};
use crate::measure::reader::{Value, parse};
use crate::measure::tape;
use crate::measure::workload::Workload;

pub(super) const SEED: u64 = 1;
pub(super) const RATE: u64 = 30;
pub(super) const CONCURRENCY: usize = 3;
pub(super) const POPULATION: u64 = 12;

/// The sizes of the kind's workload over 128, so a run of the three phases compares few bytes: 60
/// steady requests at offsets that mostly stand between two turns, a tenth of them misses, and one
/// second of saturation. The tape's open section holds 90 rows, half more than the steady phase
/// takes.
pub(super) const WORKLOAD: &str = r#"{
 "kind": "io2",
 "inputs": [],
 "sizes": {
  "object_bytes": [64, 123, 1883, 63],
  "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1],
  "large_object_bytes": 1883,
  "volume_gib": 1,
  "population_objects": 12,
  "keys": "uniform"
 },
 "rates": {"concurrency": 3, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 3, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The tape of [`WORKLOAD`] for [`SEED`], as the repository's tape writer gives it.
pub(super) fn tape_text() -> String {
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
    let mut written = Vec::new();
    tape::write(&workload, SEED, &mut written).expect("the tape is written");
    String::from_utf8(written).expect("the tape is UTF-8")
}

/// Writes `text` as the file `name` of `directory` and returns its path.
pub(super) fn written(directory: &Path, name: &str, text: &str) -> PathBuf {
    let path = directory.join(name);
    let mut file = std::fs::File::create_new(&path).expect("the file is made");
    file.write_all(text.as_bytes())
        .expect("the file is written");
    path
}

/// One row of the tape as its writer wrote it, with the sizes of its class.
#[derive(Clone, Copy, Debug)]
pub(super) struct Asked {
    pub(super) key: u64,
    pub(super) metadata: usize,
    pub(super) body: usize,
}

pub(super) struct Case {
    pub(super) tape: Tape,
    pub(super) load: Vec<Asked>,
    pub(super) steady: Vec<Asked>,
    pub(super) saturation: Vec<Asked>,
}

fn whole(value: &Value) -> u64 {
    match value {
        Value::Integer(number) => *number,
        other => panic!("{other:?} is no whole number"),
    }
}

fn or_null(value: &Value) -> Option<u64> {
    (*value != Value::Null).then(|| whole(value))
}

fn string(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        other => panic!("{other:?} is no string"),
    }
}

fn member<'v>(value: &'v Value, name: &str) -> Option<&'v Value> {
    let Value::Object(members) = value else {
        return None;
    };
    let found = members.iter().find(|(key, _)| key == name);
    found.map(|(_, value)| value)
}

impl Case {
    pub(super) fn new() -> Case {
        let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
        let tape_text = tape_text();
        let plan = Plan::new(
            "case",
            workload.object_bytes(),
            workload.metadata_bytes(),
            workload.concurrency(),
            workload.steady_s(),
            workload.saturation_s(),
        )
        .expect("the plan holds the workload's values");
        let tape = Tape::read(&tape_text, plan).expect("the tape reads");
        let mut sections: Vec<Vec<Asked>> = Vec::new();
        for line in tape_text.lines().skip(1) {
            match parse(line.as_bytes()).expect("a tape line is JSON") {
                Value::Array(row) => {
                    let class = whole(&row[3]) as usize;
                    let asked = Asked {
                        key: whole(&row[2]),
                        metadata: workload.metadata_bytes()[class] as usize,
                        body: workload.object_bytes()[class] as usize,
                    };
                    sections.last_mut().expect("a section is open").push(asked);
                }
                _ => sections.push(Vec::new()),
            }
        }
        let [load, mut steady, saturation] = <[Vec<Asked>; 3]>::try_from(sections).expect("three");
        let taken = (RATE * workload.steady_s()) as usize;
        assert!(
            steady.len() > taken,
            "the open section holds rows behind the steady phase's"
        );
        steady.truncate(taken);
        Case {
            tape,
            load,
            steady,
            saturation,
        }
    }

    /// Runs `drive` on `rig` and returns the file it wrote with how it ended.
    pub(super) fn run<E>(
        &self,
        rig: &mut Rig,
        drive: impl FnOnce(&mut Rig, &Tape, &mut Vec<u8>) -> Result<(), E>,
    ) -> (File, Result<(), E>) {
        let mut out = Vec::new();
        let ended = drive(rig, &self.tape, &mut out);
        let text = String::from_utf8(out).expect("the samples file is UTF-8");
        (File::read(&text), ended)
    }

    /// The count of GETs of `key` among the first `rows` steady requests.
    pub(super) fn steady_gets(&self, key: u64, rows: usize) -> usize {
        let of_key = |asked: &&Asked| asked.key == key;
        self.steady[..rows].iter().filter(of_key).count()
    }

    /// The key of saturation request `at` and its place among the GETs of that key in a run with
    /// no fault: behind the steady phase's and the saturation requests ahead of it. A loaded key
    /// has no read-back.
    pub(super) fn saturation_get(&self, at: usize) -> (u64, usize) {
        let key = self.saturation[at].key;
        let ahead = self.saturation[..at]
            .iter()
            .filter(|asked| asked.key == key);
        (
            key,
            self.steady_gets(key, self.steady.len()) + ahead.count(),
        )
    }
}

/// The driver on `rig`, writing to `out`.
pub(super) fn drive(rig: &mut Rig, tape: &Tape, out: &mut Vec<u8>) -> Result<(), Stop> {
    super::drive(rig, tape, out)
}

/// A second copy of the content rule: byte `at` of the stream of `key` is byte `at % 8`, in little
/// endian, of the SplitMix64 output for the state `splitmix(key) + at / 8`.
pub(super) fn content(key: u64, bytes: usize) -> Vec<u8> {
    let splitmix = |state: u64| {
        let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let first = splitmix(key);
    let byte = |at: usize| splitmix(first.wrapping_add(at as u64 / 8)).to_le_bytes()[at % 8];
    (0..bytes).map(byte).collect()
}

/// What the rig's client reads where the stand-in reads 0 and names nothing: its clock starts
/// above 0, its wall clock and its one member are no zero, and its owner follows the key.
pub(super) const ORIGIN_US: u64 = 7_000_000_123;
pub(super) const UNIX_US: u64 = 1_797_300_000_000_000;
pub(super) const MEMBER: (&str, u64) = ("window", 8);

/// The owner the rig names for a request of `key`: none for every fourth key.
pub(super) fn owner(key: u64) -> Option<u64> {
    (key % 4 != 3).then_some(key % 4)
}

/// What a rig does to one decision of the stand-in.
#[derive(Clone, Debug)]
pub(super) enum Change {
    /// Flips one bit of the byte at this offset of a hit's metadata and body.
    Flip(usize),
    /// Drops the last byte of a hit's body.
    Short,
    /// Adds one byte behind a hit's body.
    Long,
    /// Adds one byte behind a hit's metadata, the body's first, and leaves the body whole.
    LongMetadata,
    To(Decision),
    /// Hands the decision over this many turns late.
    Hold(u64),
}

/// The stand-in with planted faults. A request is named by its operation, its key and its
/// place among the admitted requests of that operation and key, counted from 0. The rig's records
/// and its busy span are on the stand-in's clock, which is the sample clock of a driver that takes
/// its zero from the client.
#[derive(Default)]
pub(super) struct Rig {
    inner: StandIn,
    /// Every call is answered `busy` while the stand-in's clock reads inside this span.
    pub(super) busy_us: Range<u64>,
    /// Each request whose decision changes, as `(put, key, place)`, with its change.
    changes: Vec<((bool, u64, usize), Change)>,
    /// The count of decisions the rig changed.
    pub(super) changed: usize,
    /// Each admitted GET: the clock at its call and its key.
    pub(super) gets: Vec<(u64, u64)>,
    /// Each admitted PUT: its key, its metadata and its body.
    pub(super) puts: Vec<(u64, Vec<u8>, Vec<u8>)>,
    /// The clock at each turn's start and the count of requests in flight there.
    pub(super) turns: Vec<(u64, usize)>,
    named: HashMap<u64, (bool, u64, usize)>,
    places: HashMap<(bool, u64), usize>,
    held: Vec<(u64, Decided)>,
    flying: usize,
}

impl Rig {
    /// A rig that changes the decision of the GET of `key` at `place`.
    pub(super) fn get(key: u64, place: usize, change: Change) -> Rig {
        Rig::default().and_get(key, place, change)
    }

    /// The rig with a change of the decision of the GET of `key` at `place` beside its others.
    pub(super) fn and_get(mut self, key: u64, place: usize, change: Change) -> Rig {
        self.changes.push(((false, key, place), change));
        self
    }

    /// A rig that changes the decision of the PUT of `key` at `place`.
    pub(super) fn put(key: u64, place: usize, change: Change) -> Rig {
        Rig {
            changes: vec![((true, key, place), change)],
            ..Rig::default()
        }
    }

    fn admitted(&mut self, token: u64, put: bool, key: u64) -> Admission {
        if self.busy_us.contains(&self.inner.now_us()) {
            return Admission::Busy;
        }
        let place = self.places.entry((put, key)).or_default();
        self.named.insert(token, (put, key, *place));
        *place += 1;
        self.flying += 1;
        Admission::Admitted
    }
}

impl Client for Rig {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        let admission = self.admitted(token, false, key);
        if admission == Admission::Admitted {
            self.gets.push((self.inner.now_us(), key));
            self.inner.get(token, key);
        }
        admission
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        let admission = self.admitted(token, true, key);
        if admission == Admission::Admitted {
            self.puts.push((key, metadata.to_vec(), body.to_vec()));
            self.inner.put(token, key, metadata, body);
        }
        admission
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.turns.push((self.inner.now_us(), self.flying));
        let mut fresh = Vec::new();
        self.inner.poll(&mut fresh);
        let now_us = self.inner.now_us();
        let before = decided.len();
        for mut one in fresh {
            let request = self.named[&one.token];
            let (_, key, _) = request;
            one.owner = owner(key);
            let change = self.changes.iter().find(|(named, _)| *named == request);
            self.changed += usize::from(change.is_some());
            match (change.map(|(_, change)| change), &mut one.decision) {
                (None, _) => {}
                (Some(Change::To(to)), decision) => *decision = to.clone(),
                (Some(Change::Hold(turns)), _) => {
                    self.held.push((now_us + turns * TURN_US, one));
                    continue;
                }
                (Some(Change::Flip(at)), Decision::Hit { metadata, body }) => {
                    if *at < metadata.len() {
                        metadata[*at] ^= 1;
                    } else {
                        body[*at - metadata.len()] ^= 1;
                    }
                }
                (Some(Change::Short), Decision::Hit { body, .. }) => drop(body.pop()),
                (Some(Change::Long), Decision::Hit { body, .. }) => body.push(0),
                (Some(Change::LongMetadata), Decision::Hit { metadata, body }) => {
                    metadata.push(body[0]);
                }
                (Some(change), decision) => panic!("{change:?} meets {decision:?}"),
            }
            decided.push(one);
        }
        let (due, held) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(at_us, _)| *at_us <= now_us);
        self.held = held;
        decided.extend(due.into_iter().map(|(_, one): (u64, Decided)| one));
        self.flying -= decided.len() - before;
    }

    fn members(&self) -> BTreeMap<String, u64> {
        BTreeMap::from([(MEMBER.0.to_owned(), MEMBER.1)])
    }

    fn now_us(&self) -> u64 {
        ORIGIN_US + self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        UNIX_US
    }
}

/// One row of a samples file, with its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sample {
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) end_us: u64,
    pub(super) op: String,
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) outcome: String,
    pub(super) compared: Option<u64>,
    pub(super) attempted_us: u64,
    pub(super) owner: Option<u64>,
    pub(super) line: String,
}

/// One phase of a samples file; `end_us` is `None` where the file holds no closing line for it.
#[derive(Clone, Debug)]
pub(super) struct Span {
    pub(super) name: String,
    pub(super) begin_us: u64,
    pub(super) end_us: Option<u64>,
    pub(super) rows: Vec<Sample>,
}

#[derive(Clone, Debug)]
pub(super) struct File {
    pub(super) lines: Vec<String>,
    pub(super) spans: Vec<Span>,
}

impl File {
    pub(super) fn read(text: &str) -> File {
        assert!(text.ends_with('\n'), "the file ends with a line feed");
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let mut spans: Vec<Span> = Vec::new();
        for line in &lines {
            let value = parse(line.as_bytes()).expect("a samples line is JSON");
            if let Value::Array(row) = &value {
                assert_eq!(row.len(), 10, "{line}");
                let span = spans.last_mut().expect("a row stands in a phase");
                assert_eq!(span.end_us, None, "a row stands in an open phase");
                span.rows.push(Sample {
                    intended_us: whole(&row[0]),
                    start_us: whole(&row[1]),
                    end_us: whole(&row[2]),
                    op: string(&row[3]),
                    key: whole(&row[4]),
                    bytes: whole(&row[5]),
                    outcome: string(&row[6]),
                    compared: or_null(&row[7]),
                    attempted_us: whole(&row[8]),
                    owner: or_null(&row[9]),
                    line: line.clone(),
                });
            } else if let Some(name) = member(&value, "phase") {
                match (member(&value, "begin_us"), member(&value, "end_us")) {
                    (Some(begin_us), None) => spans.push(Span {
                        name: string(name),
                        begin_us: whole(begin_us),
                        end_us: None,
                        rows: Vec::new(),
                    }),
                    (None, Some(end_us)) => {
                        let span = spans.last_mut().expect("a phase is open");
                        assert_eq!((&span.name, span.end_us), (&string(name), None), "{line}");
                        span.end_us = Some(whole(end_us));
                    }
                    _ => panic!("{line} is no phase line"),
                }
            }
        }
        File { lines, spans }
    }

    pub(super) fn span(&self, name: &str) -> &Span {
        let found = self.spans.iter().find(|span| span.name == name);
        found.unwrap_or_else(|| panic!("the file holds no phase {name}"))
    }

    /// The GET rows of the steady phase, in the file's order.
    pub(super) fn steady_gets(&self) -> Vec<&Sample> {
        let rows = self.span("steady").rows.iter();
        rows.filter(|row| row.op == "get").collect()
    }

    pub(super) fn last(&self) -> &str {
        self.lines.last().expect("the file holds a line")
    }

    /// The index among the file's lines of row `row` of `phase`.
    pub(super) fn line_of(&self, phase: &str, row: usize) -> usize {
        let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
        let opened = self
            .lines
            .iter()
            .position(|line| line.starts_with(&opening));
        opened.expect("the phase opens") + 1 + row
    }

    /// The closing line's `hits`, `compared_bytes`, `fills` and `read_back`.
    pub(super) fn closed(&self) -> [u64; 4] {
        let last = parse(self.last().as_bytes()).expect("the last line is JSON");
        let closed = member(&last, "closed").expect("the file closes");
        ["hits", "compared_bytes", "fills", "read_back"]
            .map(|name| whole(member(closed, name).expect("the closing line holds the count")))
    }
}

/// The run stopped at a hit of `key` in `phase` whose bytes differ from the key's content at
/// `offset`: no line closes the file, and its last line is the failed line of that hit.
pub(super) fn stops_at(file: &File, phase: &str, key: u64, offset: usize) {
    let closes = file
        .lines
        .iter()
        .any(|line| line.starts_with("{\"closed\""));
    assert!(
        !closes,
        "the file closes where a failed line of phase {phase} is due"
    );
    let failed = format!(
        "{{\"failed\":{{\"phase\":\"{phase}\",\"key\":{key},\"why\":\"differs\",\"offset\":{offset}}}}}"
    );
    assert_eq!(file.last(), failed);
}

/// The ways a returned object differs from the content of `asked`, each with the first offset at
/// which it differs: a wrong byte in the metadata's place, a wrong byte of the body, a short body,
/// a long body, and a metadata one byte long over a whole body.
pub(super) fn differences(asked: &Asked) -> [(Change, usize); 5] {
    let (body_at, whole) = (asked.metadata + 9, asked.metadata + asked.body);
    [
        (Change::Flip(1), 1),
        (Change::Flip(body_at), body_at),
        (Change::Short, whole - 1),
        (Change::Long, whole),
        (Change::LongMetadata, asked.metadata),
    ]
}
