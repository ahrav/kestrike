//! The tests use scripted host facts to check writer admission order, process rechecks, and record-read spacing.

use std::collections::BTreeMap;

use super::clock_writer::{
    ClockWriter, Facts, FileId, FileOwner, RECORD_MAX, RECORD_SPACING_NS, RecordRefusal, STAT_MAX,
    SegmentFile, Writer, WriterRecord, living_start,
};

const BOOT: &str = "db9e86bf-88ef-4d44-9227-72b44517e344";
const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const LINE: &str = "clock-writer boot=db9e86bf-88ef-4d44-9227-72b44517e344 pid=221650 euid=994 start=401869 dev=26 ino=1061 sha256=ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n";
/// `STAT` names its process `x) Z 9 (y`; its state is `S` and its start time is 401869.
const STAT: &str = "221650 (x) Z 9 (y) S 221644 221644 221644 0 -1 4194304 116 0 1 0 0 0 0 0 20 0 1 0 401869 226390016 411 18446744073709551615 187650129985536 187650129996524 281474171832192 0 0 0 0 6 0 1 0 0 17 24 0 0 0 0 0 187650130181024 187650130182352 187650602459136 281474171833062 281474171833102 281474171833102 281474171834322 0\n";
const ROOT: u32 = 0;
const DAEMON: u32 = 994;

fn record() -> WriterRecord {
    WriterRecord {
        boot: BOOT.as_bytes().try_into().unwrap(),
        pid: 221_650,
        euid: DAEMON,
        start: 401_869,
        dev: 26,
        ino: 1061,
        sha256: DIGEST.as_bytes().try_into().unwrap(),
    }
}

#[test]
fn a_record_line_parses_to_its_members_and_prints_back() {
    assert_eq!(WriterRecord::parse(LINE.as_bytes()), Some(record()));
    assert_eq!(format!("{}\n", record()), LINE);
}

#[test]
fn a_record_whose_digest_or_boot_id_is_no_text_prints_a_line_that_parse_refuses() {
    let digest = WriterRecord {
        sha256: [0xFF; 64],
        ..record()
    };
    let line = format!("{digest}\n");
    assert_eq!(line, LINE.replace(DIGEST, &"\\xff".repeat(64)));
    assert_eq!(WriterRecord::parse(line.as_bytes()), None);

    let boot = WriterRecord {
        boot: [0xFF; 36],
        ..record()
    };
    let line = format!("{boot}\n");
    assert_eq!(line, LINE.replace(BOOT, &"\\xff".repeat(36)));
    assert_eq!(WriterRecord::parse(line.as_bytes()), None);
}

#[test]
fn parse_rejects_each_departure_from_the_line() {
    let departures = [
        ("no line feed", LINE.trim_end().to_owned()),
        ("two line feeds", format!("{LINE}\n")),
        ("a byte behind the line feed", format!("{LINE}x")),
        ("a carriage return", LINE.replace('\n', "\r\n")),
        ("a leading space", format!(" {LINE}")),
        ("two spaces", LINE.replace(" pid=", "  pid=")),
        ("a leading zero", LINE.replace("pid=221650", "pid=0221650")),
        ("a sign", LINE.replace("euid=994", "euid=+994")),
        ("process id zero", LINE.replace("pid=221650", "pid=0")),
        (
            "a process id past 32 bits",
            LINE.replace("pid=221650", "pid=4294967296"),
        ),
        (
            "a start past 64 bits",
            LINE.replace("start=401869", "start=18446744073709551616"),
        ),
        ("an empty count", LINE.replace("ino=1061", "ino=")),
        (
            "members out of order",
            LINE.replace("dev=26 ino=1061", "ino=1061 dev=26"),
        ),
        ("a member twice", LINE.replace(" dev=26", " dev=26 dev=26")),
        ("a missing member", LINE.replace(" euid=994", "")),
        ("an upper-case digest", LINE.replace("ba7816bf", "BA7816BF")),
        ("a digest of 63 digits", LINE.replace("15ad\n", "15a\n")),
        ("a digest of 65 digits", LINE.replace("15ad\n", "15ad0\n")),
        (
            "a boot id without its hyphens",
            LINE.replace("-88ef-", "088ef0"),
        ),
        ("a boot id of 35 bytes", LINE.replace("17e344", "17e34")),
        (
            "another first word",
            LINE.replace("clock-writer", "clock-probe"),
        ),
        ("an empty file", String::new()),
    ];
    for (name, line) in departures {
        assert_eq!(WriterRecord::parse(line.as_bytes()), None, "{name}");
    }
}

#[test]
fn living_start_reads_field_22_behind_the_last_parenthesis() {
    assert_eq!(living_start(STAT.as_bytes()), Some(401_869));
    for state in ["Z", "X"] {
        let ended = STAT.replace("(y) S ", &format!("(y) {state} "));
        assert_eq!(living_start(ended.as_bytes()), None, "state {state}");
    }
    for state in ["R", "D", "T", "t", "I"] {
        let living = STAT.replace("(y) S ", &format!("(y) {state} "));
        assert_eq!(living_start(living.as_bytes()), Some(401_869), "{state}");
    }
    let cut = [
        ("no line feed", STAT.trim_end().to_owned()),
        ("cut inside the start time", STAT[..85].to_owned()),
        ("cut before the start time", format!("{}\n", &STAT[..80])),
        ("no parenthesis", STAT.replace(')', "]")),
        ("a state of two bytes", STAT.replace("(y) S ", "(y) SS ")),
        (
            "a start time that is no count",
            STAT.replace(" 401869 ", " -401869 "),
        ),
    ];
    for (name, line) in cut {
        assert_eq!(living_start(line.as_bytes()), None, "{name}");
    }
}

#[test]
fn each_standing_prints_its_word() {
    let words = [
        (ClockWriter::Target, "target"),
        (ClockWriter::Admitted, "admitted"),
        (ClockWriter::NoRecord, "no-record"),
        (ClockWriter::Unseen, "unseen"),
        (ClockWriter::Unaudited, "unaudited"),
        (ClockWriter::Gone, "gone"),
        (
            ClockWriter::RecordRefused(RecordRefusal::Owner),
            "record-refused:owner",
        ),
        (
            ClockWriter::RecordRefused(RecordRefusal::Malformed),
            "record-refused:malformed",
        ),
        (
            ClockWriter::RecordRefused(RecordRefusal::Boot),
            "record-refused:boot",
        ),
        (
            ClockWriter::RecordRefused(RecordRefusal::Segment),
            "record-refused:segment",
        ),
        (
            ClockWriter::RecordRefused(RecordRefusal::SegmentOwner),
            "record-refused:segment-owner",
        ),
        (
            ClockWriter::RecordRefused(RecordRefusal::Process),
            "record-refused:process",
        ),
    ];
    for (standing, word) in words {
        assert_eq!(standing.to_string(), word);
    }
}

#[derive(Clone)]
struct Scripted {
    now: u64,
    record: Option<(FileOwner, Option<Vec<u8>>)>,
    boot: Option<Vec<u8>>,
    segment: Option<SegmentFile>,
    processes: BTreeMap<u32, Option<Vec<u8>>>,
    open: Option<u32>,
    record_reads: usize,
    named: Option<FileId>,
    reopens: usize,
    made: Option<SegmentFile>,
}

const RECORD_FILE: FileId = FileId { dev: 24, ino: 77 };

const fn owned(uid: u32, mode: u32) -> FileOwner {
    FileOwner {
        uid,
        mode,
        regular: true,
    }
}

impl Scripted {
    fn passing() -> Self {
        Self {
            now: 5_000_000_000,
            record: Some((owned(ROOT, 0o100_644), Some(LINE.as_bytes().to_vec()))),
            boot: Some(format!("{BOOT}\n").into_bytes()),
            segment: Some(SegmentFile {
                dev: 26,
                ino: 1061,
                owner: owned(DAEMON, 0o100_644),
            }),
            processes: BTreeMap::from([(221_650, Some(STAT.as_bytes().to_vec()))]),
            open: None,
            record_reads: 0,
            named: Some(RECORD_FILE),
            reopens: 0,
            made: None,
        }
    }
}

fn filled(bytes: &mut [u8], text: &[u8]) -> usize {
    let len = text.len().min(bytes.len());
    bytes[..len].copy_from_slice(&text[..len]);
    len
}

impl Facts for Scripted {
    fn monotonic(&mut self) -> Option<u64> {
        Some(self.now)
    }

    fn reopen(&mut self) {
        self.reopens += 1;
        if let Some(made) = self.made.take() {
            self.segment = Some(made);
        }
    }

    fn record(
        &mut self,
        bytes: &mut [u8; RECORD_MAX],
    ) -> Option<(FileOwner, FileId, Option<usize>)> {
        self.record_reads += 1;
        let (owner, text) = self.record.as_ref()?;
        let len = text.as_ref().map(|text| filled(bytes, text));
        Some((*owner, self.named?, len))
    }

    fn record_named(&mut self) -> Option<FileId> {
        self.named
    }

    fn boot(&mut self, bytes: &mut [u8; 37]) -> Option<usize> {
        self.boot.as_ref().map(|text| filled(bytes, text))
    }

    fn segment(&mut self) -> Option<SegmentFile> {
        self.segment
    }

    fn open(&mut self, pid: u32) -> bool {
        self.open = self.processes.contains_key(&pid).then_some(pid);
        self.open.is_some()
    }

    fn stat(&mut self, bytes: &mut [u8; STAT_MAX]) -> Option<usize> {
        let line = self.processes.get(&self.open?)?.as_ref()?;
        Some(filled(bytes, line))
    }

    fn close(&mut self) {
        self.open = None;
    }
}

fn judge() -> Writer {
    Writer::new(ROOT, [DIGEST.as_bytes().try_into().unwrap()])
}

fn standing_over(facts: &mut Scripted) -> (bool, ClockWriter) {
    let mut writer = judge();
    let ordered = writer.ordered(facts);
    (ordered, writer.standing())
}

#[test]
fn a_record_that_passes_every_clause_admits_its_process() {
    assert_eq!(
        standing_over(&mut Scripted::passing()),
        (true, ClockWriter::Admitted)
    );
}

/// An owner refusal clears the digest retained from the preceding boot refusal.
#[test]
fn an_owner_refusal_drops_the_digest_a_parsed_record_left() {
    let mut facts = Scripted::passing();
    facts.boot = Some(b"00000000-88ef-4d44-9227-72b44517e344\n".to_vec());
    let mut writer = judge();
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        writer.standing(),
        ClockWriter::RecordRefused(RecordRefusal::Boot)
    );
    let parsed = DIGEST.as_bytes().try_into().unwrap();
    assert_eq!(
        writer.seen(),
        Some(parsed),
        "a record that parses stores its digest before the later clause refuses it"
    );
    facts.record.as_mut().unwrap().0 = owned(DAEMON, 0o100_644);
    facts.now += RECORD_SPACING_NS;
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        writer.standing(),
        ClockWriter::RecordRefused(RecordRefusal::Owner)
    );
    assert_eq!(writer.seen(), None);
}

/// Each row applies a suffix of `breaks` to test refusal precedence. The assertion distinguishes competing failures only when they produce different `ClockWriter` values.
#[test]
fn admission_names_the_first_clause_that_fails() {
    use RecordRefusal as Refusal;
    type Break = fn(&mut Scripted);
    let refused = ClockWriter::RecordRefused;
    let breaks: [(ClockWriter, Break); 13] = [
        (ClockWriter::NoRecord, |facts| facts.record = None),
        (refused(Refusal::Owner), |facts| {
            facts.record.as_mut().unwrap().0.uid = DAEMON;
        }),
        (refused(Refusal::Owner), |facts| {
            facts.record.as_mut().unwrap().0.mode = 0o100_664;
        }),
        (refused(Refusal::Owner), |facts| {
            facts.record.as_mut().unwrap().0.mode = 0o100_646;
        }),
        (refused(Refusal::Owner), |facts| {
            facts.record.as_mut().unwrap().0.regular = false;
        }),
        (refused(Refusal::Malformed), |facts| {
            facts.record.as_mut().unwrap().1 = None;
        }),
        (refused(Refusal::Malformed), |facts| {
            facts.record.as_mut().unwrap().1 = Some(LINE.trim_end().as_bytes().to_vec());
        }),
        (refused(Refusal::Boot), |facts| {
            facts.boot = Some(b"00000000-88ef-4d44-9227-72b44517e344\n".to_vec());
        }),
        (refused(Refusal::Segment), |facts| {
            facts.segment.as_mut().unwrap().ino = 1062;
        }),
        (refused(Refusal::SegmentOwner), |facts| {
            facts.segment.as_mut().unwrap().owner.uid = ROOT;
        }),
        (ClockWriter::Unseen, |facts| facts.processes.clear()),
        (refused(Refusal::Process), |facts| {
            let moved = STAT.replace(" 401869 ", " 401870 ");
            facts.processes.insert(221_650, Some(moved.into_bytes()));
        }),
        (ClockWriter::Unaudited, |facts| {
            let other = LINE.replace("ba7816bf", "ca7816bf");
            facts.record.as_mut().unwrap().1 = Some(other.into_bytes());
        }),
    ];
    for first in 0..breaks.len() {
        let mut facts = Scripted::passing();
        for (_, broken) in breaks[first..].iter().rev() {
            broken(&mut facts);
        }
        let expected = breaks[first].0;
        assert_eq!(standing_over(&mut facts), (false, expected), "row {first}");
    }
    for (row, (expected, broken)) in breaks.iter().enumerate() {
        let mut facts = Scripted::passing();
        broken(&mut facts);
        assert_eq!(
            standing_over(&mut facts),
            (false, *expected),
            "row {row} with no other break"
        );
    }
}

#[test]
fn the_production_judge_admits_a_record_of_root_alone_and_each_digest_of_the_table() {
    use super::clock_writer::AUDITED_WRITERS;

    let standing = |facts: &mut Scripted| {
        let mut writer = Writer::production();
        let ordered = writer.ordered(facts);
        (ordered, writer.standing())
    };
    assert_eq!(
        Writer::production().admits_none(),
        AUDITED_WRITERS.is_empty()
    );
    assert_eq!(
        standing(&mut Scripted::passing()),
        (false, ClockWriter::Unaudited),
        "a record of root whose digest, the SHA-256 of `abc`, stands outside the table"
    );
    let mut facts = Scripted::passing();
    facts.record.as_mut().unwrap().0.uid = DAEMON;
    assert_eq!(
        standing(&mut facts),
        (false, ClockWriter::RecordRefused(RecordRefusal::Owner)),
        "a record of another owner than root"
    );
    for entry in AUDITED_WRITERS {
        let mut facts = Scripted::passing();
        let line = LINE.replace(DIGEST, entry.sha256);
        facts.record.as_mut().unwrap().1 = Some(line.into_bytes());
        assert_eq!(
            standing(&mut facts),
            (true, ClockWriter::Admitted),
            "{}",
            entry.sha256
        );
    }
}

/// The test treats every 64-digit lowercase hexadecimal segment from `README.split('`')` as an audited executable's SHA-256 digest. `AUDITED_WRITERS` must contain each such digest exactly once, and the README must name each entry's commit and release together. A record carrying the unpatched or barrier-only build's digest yields `ClockWriter::Unaudited`.
#[test]
fn the_table_holds_the_digests_the_daemon_s_readme_names_and_neither_build_that_was_left() {
    use super::clock_writer::AUDITED_WRITERS;

    const README: &str = include_str!("../../../clock-daemon/README.md");
    const LEFT: [&str; 2] = [
        "851e63284a99b75aacacf247de7cf4e88286aa2bc17bb35eb6222e027f586cea",
        "3833149cd3c218ab343adfa8c2c942a22690153d7fa0d399d06ffe15ee948dbd",
    ];

    let digest = |word: &&str| {
        word.len() == 64
            && word
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let mut named: Vec<&str> = README.split('`').filter(digest).collect();
    named.sort_unstable();
    named.dedup();
    let mut held: Vec<&str> = AUDITED_WRITERS.iter().map(|entry| entry.sha256).collect();
    held.sort_unstable();
    assert_eq!(held, named);
    assert_eq!(
        AUDITED_WRITERS,
        [super::clock_writer::AuditedWriter {
            sha256: "1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4b",
            version: "2.0.3",
            commit: "75b754b234c7001021300a3ee10876e98cdfbc71",
        }]
    );
    let patch = include_bytes!(
        "../../../clock-daemon/patches/0001-one-ordered-writer-keeps-the-segment.patch"
    );
    let patched: String = <sha2::Sha256 as sha2::Digest>::digest(patch)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        patched,
        "dcc8967a8757a7737ab54bd5cf45a99c83b8be7a453faad0e40246315f5fce2c"
    );
    for entry in AUDITED_WRITERS {
        let source = format!(
            "`aws/clock-bound` at `{}` (release {})",
            entry.commit, entry.version
        );
        assert!(README.contains(&source), "{source}");
    }
    for left in LEFT {
        let mut facts = Scripted::passing();
        let line = LINE.replace(DIGEST, left);
        facts.record.as_mut().unwrap().1 = Some(line.into_bytes());
        let mut writer = Writer::production();
        assert_eq!(
            (writer.ordered(&mut facts), writer.standing()),
            (false, ClockWriter::Unaudited),
            "{left}"
        );
    }
}

#[test]
fn admission_refuses_each_unread_or_cut_input() {
    use RecordRefusal as Refusal;
    type Break = fn(&mut Scripted);
    let refused = ClockWriter::RecordRefused;
    let rows: [(&str, ClockWriter, Break); 9] = [
        (
            "a record that fills its buffer",
            refused(Refusal::Malformed),
            |facts| {
                let mut long = LINE.trim_end().as_bytes().to_vec();
                long.resize(RECORD_MAX, b' ');
                facts.record.as_mut().unwrap().1 = Some(long);
            },
        ),
        ("an unread boot id", refused(Refusal::Boot), |facts| {
            facts.boot = None;
        }),
        (
            "a boot id without its line feed",
            refused(Refusal::Boot),
            |facts| {
                facts.boot = Some(BOOT.as_bytes().to_vec());
            },
        ),
        ("no open segment", refused(Refusal::Segment), |facts| {
            facts.segment = None;
        }),
        ("another device", refused(Refusal::Segment), |facts| {
            facts.segment.as_mut().unwrap().dev = 27;
        }),
        (
            "a segment its group can write",
            refused(Refusal::SegmentOwner),
            |facts| {
                facts.segment.as_mut().unwrap().owner.mode = 0o100_664;
            },
        ),
        (
            "a process whose stat read fails",
            ClockWriter::Unseen,
            |facts| {
                facts.processes.insert(221_650, None);
            },
        ),
        (
            "a process that ended and is not reaped",
            ClockWriter::Unseen,
            |facts| {
                let ended = STAT.replace("(y) S ", "(y) Z ");
                facts.processes.insert(221_650, Some(ended.into_bytes()));
            },
        ),
        (
            "a stat line that fills its buffer",
            ClockWriter::Unseen,
            |facts| {
                let mut long = STAT.trim_end().as_bytes().to_vec();
                long.resize(STAT_MAX, b' ');
                facts.processes.insert(221_650, Some(long));
            },
        ),
    ];
    for (name, expected, broken) in rows {
        let mut facts = Scripted::passing();
        broken(&mut facts);
        assert_eq!(standing_over(&mut facts), (false, expected), "{name}");
    }
}

#[test]
fn each_answer_rereads_the_admitted_process_and_the_segment_file() {
    type Break = fn(&mut Scripted);
    let rows: [(&str, ClockWriter, Break); 6] = [
        ("a failed read", ClockWriter::Gone, |facts| {
            facts.processes.insert(221_650, None);
        }),
        ("state Z", ClockWriter::Gone, |facts| {
            let ended = STAT.replace("(y) S ", "(y) Z ");
            facts.processes.insert(221_650, Some(ended.into_bytes()));
        }),
        ("state X", ClockWriter::Gone, |facts| {
            let ended = STAT.replace("(y) S ", "(y) X ");
            facts.processes.insert(221_650, Some(ended.into_bytes()));
        }),
        ("another start time", ClockWriter::Gone, |facts| {
            let moved = STAT.replace(" 401869 ", " 401870 ");
            facts.processes.insert(221_650, Some(moved.into_bytes()));
        }),
        (
            "a segment others can write",
            ClockWriter::RecordRefused(RecordRefusal::SegmentOwner),
            |facts| facts.segment.as_mut().unwrap().owner.mode = 0o100_646,
        ),
        (
            "a segment of another owner",
            ClockWriter::RecordRefused(RecordRefusal::SegmentOwner),
            |facts| facts.segment.as_mut().unwrap().owner.uid = ROOT,
        ),
    ];
    for (name, expected, broken) in rows {
        let mut facts = Scripted::passing();
        let mut writer = judge();
        assert!(writer.ordered(&mut facts), "{name}");
        assert!(writer.ordered(&mut facts), "{name}: an unchanged host");
        broken(&mut facts);
        assert!(!writer.ordered(&mut facts), "{name}");
        assert_eq!(writer.standing(), expected, "{name}");
        assert_eq!(facts.open, None, "{name}: the descriptor is closed");
    }
}

#[test]
fn the_record_is_read_at_most_once_in_the_spacing_while_no_process_is_admitted() {
    const MS: u64 = 1_000_000;
    assert_eq!(RECORD_SPACING_NS, 100 * MS);
    let mut facts = Scripted {
        record: None,
        ..Scripted::passing()
    };
    let start = facts.now;
    let mut writer = judge();
    for (at_ms, reads) in [(0, 1), (99, 1), (100, 2), (199, 2), (200, 3)] {
        facts.now = start + at_ms * MS;
        assert!(!writer.ordered(&mut facts), "at {at_ms} ms");
        assert_eq!(facts.record_reads, reads, "at {at_ms} ms");
        assert_eq!(writer.standing(), ClockWriter::NoRecord);
    }
    facts.record = Scripted::passing().record;
    facts.now = start + 300 * MS;
    assert!(writer.ordered(&mut facts));
    assert_eq!(
        (facts.record_reads, writer.standing()),
        (4, ClockWriter::Admitted)
    );
}

#[test]
fn a_process_that_ended_is_reported_gone_until_the_record_is_read_again() {
    const MS: u64 = 1_000_000;
    let mut facts = Scripted::passing();
    let start = facts.now;
    let mut writer = judge();
    assert!(writer.ordered(&mut facts));
    facts.now = start + 1_000 * MS;
    facts.processes.clear();
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        (facts.record_reads, writer.standing()),
        (1, ClockWriter::Gone)
    );
    facts.now = start + 1_099 * MS;
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        (facts.record_reads, writer.standing()),
        (1, ClockWriter::Gone)
    );
    facts.now = start + 1_100 * MS;
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        (facts.record_reads, writer.standing()),
        (2, ClockWriter::Unseen)
    );
}

#[test]
fn a_record_that_is_withdrawn_or_replaced_ends_the_admission_of_a_living_process() {
    for named in [None, Some(FileId { dev: 24, ino: 78 })] {
        let mut facts = Scripted::passing();
        let mut writer = judge();
        assert!(writer.ordered(&mut facts));
        assert!(writer.ordered(&mut facts));
        facts.named = named;
        assert!(!writer.ordered(&mut facts), "{named:?}");
        assert_eq!(writer.standing(), ClockWriter::NoRecord, "{named:?}");
        assert_eq!(facts.open, None, "{named:?}: the descriptor is closed");
    }
}

#[test]
fn a_held_stat_descriptor_reads_its_own_process_and_fails_once_that_process_is_reaped() {
    use super::clock_writer::LinuxFacts;

    let mut child = super::segment_v2_tests::sleeper();
    let mut process = None;
    let mut facts = LinuxFacts {
        segment: &mut None,
        marker: &mut None,
        paths: None,
        record: std::path::Path::new("/nonexistent"),
        process: &mut process,
    };
    let mut line = [0; STAT_MAX];
    assert!(facts.open(child.id()));
    let len = facts.stat(&mut line).expect("a living child's line");
    let start = living_start(&line[..len]).expect("a living child's start time");
    assert!(line.starts_with(format!("{} (", child.id()).as_bytes()));

    child.kill().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let ended = loop {
        let len = facts
            .stat(&mut line)
            .expect("an unreaped child still answers");
        if living_start(&line[..len]).is_none() {
            break String::from_utf8_lossy(&line[..len]).into_owned();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the killed child lives"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert!(
        ended.contains(") Z ") && ended.contains(&format!(" {start} ")),
        "ended and not reaped, the line keeps its start time under state Z: {ended}"
    );
    child.wait().unwrap();
    assert_eq!(
        facts.stat(&mut line),
        None,
        "the descriptor names the reaped process, whichever process takes its number"
    );
    assert!(
        !facts.open(child.id()),
        "no process answers under the number"
    );
}

#[test]
fn the_inputs_are_opened_again_ahead_of_each_admission_and_at_no_call_under_an_admitted_process() {
    const MS: u64 = 1_000_000;
    let anew = SegmentFile {
        dev: 26,
        ino: 2000,
        owner: owned(DAEMON, 0o100_644),
    };
    let renamed = LINE.replace("ino=1061", "ino=2000").into_bytes();
    let mut facts = Scripted::passing();
    facts.record.as_mut().unwrap().1 = Some(renamed);
    let start = facts.now;
    let mut writer = judge();
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        (facts.reopens, writer.standing()),
        (1, ClockWriter::RecordRefused(RecordRefusal::Segment)),
        "a record that names another file than the one the host holds behind its reopening"
    );
    facts.made = Some(anew);
    facts.now = start + 99 * MS;
    assert!(!writer.ordered(&mut facts));
    assert_eq!(facts.reopens, 1, "inside the spacing");
    facts.now = start + 100 * MS;
    assert!(
        writer.ordered(&mut facts),
        "the file opened in this admission is judged against the record read in it"
    );
    assert_eq!((facts.reopens, facts.segment), (2, Some(anew)));

    facts.made = Some(Scripted::passing().segment.unwrap());
    facts.now = start + 500 * MS;
    assert!(writer.ordered(&mut facts));
    assert_eq!(
        (facts.reopens, facts.segment),
        (2, Some(anew)),
        "under an admitted process the host keeps its file"
    );
    facts.processes.clear();
    assert!(!writer.ordered(&mut facts));
    assert_eq!(
        (facts.reopens, writer.standing()),
        (2, ClockWriter::Gone),
        "the call that ends an admission opens nothing"
    );
    facts.now = start + 600 * MS;
    assert!(!writer.ordered(&mut facts));
    assert_eq!(facts.reopens, 3);
}

#[test]
fn a_host_with_paths_takes_the_file_its_segment_path_names_and_opens_an_absent_marker() {
    use super::clock_writer::LinuxFacts;
    use std::os::unix::fs::MetadataExt;

    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "clock-writer", 0o700);
    let paths = (dir.join("shm0"), dir.join("vmclock0"));
    let record = dir.join("record");
    let (mut segment, mut marker, mut process) = (None, None, None);
    let mut reopened = |paths: Option<&(std::path::PathBuf, std::path::PathBuf)>| {
        let mut facts = LinuxFacts {
            segment: &mut segment,
            marker: &mut marker,
            paths,
            record: &record,
            process: &mut process,
        };
        facts.reopen();
        let held = facts.segment().map(|file| file.ino);
        (held, facts.marker.is_some())
    };
    let make = |content: &[u8]| {
        let next = dir.join("next");
        std::fs::write(&next, content).unwrap();
        std::fs::rename(&next, &paths.0).unwrap();
        std::fs::metadata(&paths.0).unwrap().ino()
    };
    assert_eq!(
        reopened(Some(&paths)),
        (None, false),
        "no file at either path"
    );
    let first = make(b"first");
    assert_eq!(reopened(None), (None, false), "a host without paths");
    assert_eq!(reopened(Some(&paths)), (Some(first), false));
    std::fs::write(&paths.1, b"marker").unwrap();
    assert_eq!(reopened(Some(&paths)), (Some(first), true));
    let second = make(b"second");
    assert_ne!(first, second, "premise: the path names another file");
    assert_eq!(reopened(None), (Some(first), true), "a host without paths");
    assert_eq!(reopened(Some(&paths)), (Some(second), true));
    std::fs::remove_file(&paths.0).unwrap();
    std::fs::remove_file(&paths.1).unwrap();
    assert_eq!(
        reopened(Some(&paths)),
        (Some(second), true),
        "paths that open no file keep the held descriptors"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_fifo_at_either_path_does_not_hold_a_reopen() {
    use super::clock_writer::LinuxFacts;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;

    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "clock-writer-fifo", 0o700);
    let paths = (dir.join("shm0"), dir.join("vmclock0"));
    for path in [&paths.0, &paths.1] {
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives across the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(std::fs::metadata(path).unwrap().file_type().is_fifo());
    }
    let (done, waited) = std::sync::mpsc::channel();
    let opener = paths.clone();
    std::thread::spawn(move || {
        let (mut segment, mut marker, mut process) = (None, None, None);
        let mut facts = LinuxFacts {
            segment: &mut segment,
            marker: &mut marker,
            paths: Some(&opener),
            record: std::path::Path::new("/nonexistent"),
            process: &mut process,
        };
        let counted = crate::instrument::allocations;
        let before = counted();
        drop(std::hint::black_box(Box::new(before)));
        let control = counted() - before;
        let before = counted();
        facts.reopen();
        let allocated = counted() - before;
        let regular = facts.segment().map(|file| file.owner.regular);
        let _ = done.send((regular, facts.marker.is_some(), (control, allocated)));
    });
    let opened = waited.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(
        opened,
        Ok((None, false, (1, 0))),
        "each open returns with no writer at the FIFO, the host keeps neither descriptor, and the refusals of both \
         files allocate nothing, where the control's one box counts"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
