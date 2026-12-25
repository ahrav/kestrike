//! The endings record over plain values: each ending's line, the arrival count, the latch, the form its reader
//! takes, and the input that arms it.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

use super::super::cell::binding::{Binder, Host};
use super::super::cell::commands::{Owner, own_euid};
use super::super::cell::ops::{Op, Request};
use super::commands::{Cased, Worded, owner_under, start_under};
use super::commands_tests::Lingering;
use super::commands_tests::custody::Cycle;
use super::endings::{Ended, Ending, Line, Phase, Read, Record, filed, read};
use super::hold::{self, Journal};
use super::instants::Given;
use crate::bind::authority_tests::owner_setup;
use crate::net::{Status, UploadOutcome};

/// What the journal double of a case holds: the bytes appended to it, and whether its syncs fail.
#[derive(Default)]
pub(super) struct Kept {
    pub(super) bytes: RefCell<Vec<u8>>,
    pub(super) unsynced: Cell<bool>,
}

impl Kept {
    pub(super) fn lines(&self) -> Vec<Line> {
        let text = String::from_utf8(self.bytes.borrow().clone()).unwrap();
        let line = |line| serde_json::from_str(line).unwrap();
        text.lines().map(line).collect()
    }
}

struct Journaled(Rc<Kept>);

impl Journal for Journaled {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        match self.0.unsynced.get() {
            true => Err(io::ErrorKind::Other.into()),
            false => Ok(()),
        }
    }
}

/// The creator of a record over `kept`, whatever directory and name the record states.
pub(super) fn journaled(kept: &Rc<Kept>) -> impl Fn(&Path, &str) -> io::Result<Box<dyn Journal>> {
    let kept = Rc::clone(kept);
    move |_, _| Ok(Box::new(Journaled(Rc::clone(&kept))))
}

fn ended(op: Op, key: u64, ending: Ending, phase: Option<Phase>) -> Ended {
    let request = Request {
        op,
        key,
        version: 6,
        class: 0,
    };
    Ended {
        request,
        ending,
        phase,
    }
}

/// The record of start 2 of cycle 4 of `run-a` under session 77, over the journal double.
fn record() -> (Record, Rc<Kept>) {
    let kept = Rc::new(Kept::default());
    let record = Record::new(Path::new("/nowhere"), ("run-a", 4), 2, 77);
    (record, kept)
}

/// Each ending's line, every member's text written out. A failed put holds the owner's number at each stage and
/// every other ending holds `null` there, a put the client admitted holds its stage and every other end `null`,
/// and a turn with no reading of the cell's clock holds `null` for it.
#[test]
fn each_ending_s_line_holds_its_word_a_status_beside_failed_alone_and_a_stage_beside_an_admitted_put_alone()
 {
    let (mut record, kept) = record();
    let (begin, reserve, data) = (Phase::Begin, Phase::Reserve, Phase::Data);
    let admitted = [
        (Ending::Failed(3), begin),
        (Ending::Failed(3), reserve),
        (Ending::Failed(5), reserve),
        (Ending::Failed(14), data),
        (Ending::Published, data),
        (Ending::NotStarted, begin),
        (Ending::Unknown, reserve),
        (Ending::Cancelled, data),
        (Ending::Shape, begin),
    ];
    let fills = admitted.map(|(ending, phase)| (Op::Fill, ending, Some(phase)));
    let unadmitted =
        [Ending::Late, Ending::Unsent, Ending::Unstarted].map(|end| (Op::Fill, end, None));
    let invalidations =
        [Ending::Acked, Ending::Late, Ending::Unsent].map(|end| (Op::Invalidate, end, None));
    let ends = fills.into_iter().chain(unadmitted).chain(invalidations);
    for (seq, (op, ending, phase)) in (0..).zip(ends) {
        let turn_us = (seq > 0).then_some(9_000 + seq);
        record.ended(ended(op, 40 + seq, ending, phase), turn_us);
    }
    record.written(&journaled(&kept));
    let tenure = r#"{"form":1,"run":"run-a","cycle":4,"start":2,"session":77,"#;
    let ends = r#"
"seq":0,"op":"fill","key":40,"version":6,"arrival":1,"ending":"failed","status":3,"phase":"begin","turn_us":null}
"seq":1,"op":"fill","key":41,"version":6,"arrival":1,"ending":"failed","status":3,"phase":"reserve","turn_us":9001}
"seq":2,"op":"fill","key":42,"version":6,"arrival":1,"ending":"failed","status":5,"phase":"reserve","turn_us":9002}
"seq":3,"op":"fill","key":43,"version":6,"arrival":1,"ending":"failed","status":14,"phase":"data","turn_us":9003}
"seq":4,"op":"fill","key":44,"version":6,"arrival":1,"ending":"published","status":null,"phase":"data","turn_us":9004}
"seq":5,"op":"fill","key":45,"version":6,"arrival":1,"ending":"not-started","status":null,"phase":"begin","turn_us":9005}
"seq":6,"op":"fill","key":46,"version":6,"arrival":1,"ending":"unknown","status":null,"phase":"reserve","turn_us":9006}
"seq":7,"op":"fill","key":47,"version":6,"arrival":1,"ending":"cancelled","status":null,"phase":"data","turn_us":9007}
"seq":8,"op":"fill","key":48,"version":6,"arrival":1,"ending":"shape","status":null,"phase":"begin","turn_us":9008}
"seq":9,"op":"fill","key":49,"version":6,"arrival":1,"ending":"late","status":null,"phase":null,"turn_us":9009}
"seq":10,"op":"fill","key":50,"version":6,"arrival":1,"ending":"unsent","status":null,"phase":null,"turn_us":9010}
"seq":11,"op":"fill","key":51,"version":6,"arrival":1,"ending":"unstarted","status":null,"phase":null,"turn_us":9011}
"seq":12,"op":"invalidate","key":52,"version":6,"arrival":1,"ending":"acked","status":null,"phase":null,"turn_us":9012}
"seq":13,"op":"invalidate","key":53,"version":6,"arrival":1,"ending":"late","status":null,"phase":null,"turn_us":9013}
"seq":14,"op":"invalidate","key":54,"version":6,"arrival":1,"ending":"unsent","status":null,"phase":null,"turn_us":9014}"#;
    let expected: String = (ends.lines().skip(1))
        .map(|end| format!("{tenure}{end}\n"))
        .collect();
    assert_eq!(String::from_utf8(kept.bytes.take()).unwrap(), expected);
    // The stage is the operations' own: none for a put the client did not admit.
    assert_eq!(Phase::of(false, true, 3), None);
    let stages = [(false, 0), (true, 0), (true, 1)].map(|(took, n)| Phase::of(true, took, n));
    assert_eq!(stages, [Some(begin), Some(reserve), Some(data)]);
    // The status is the number the owner sent.
    let uploaded = [
        UploadOutcome::Failed(Status::Contended),
        UploadOutcome::Failed(Status::ObjectPressure),
        UploadOutcome::Published,
        UploadOutcome::NotStarted,
        UploadOutcome::Unknown,
    ];
    let client_s = [
        Ending::Failed(3),
        Ending::Failed(5),
        Ending::Published,
        Ending::NotStarted,
        Ending::Unknown,
    ];
    assert_eq!(uploaded.map(Ending::uploaded), client_s);
}

#[test]
fn a_request_handed_three_times_counts_1_2_3_and_another_key_version_or_operation_counts_from_1() {
    let (mut record, kept) = record();
    let fill = ended(Op::Fill, 7, Ending::Late, None);
    let other_version = Request {
        version: 1,
        ..fill.request
    };
    let handed = [
        fill,
        fill,
        fill,
        ended(Op::Fill, 8, Ending::Late, None),
        Ended {
            request: other_version,
            ..fill
        },
        ended(Op::Invalidate, 7, Ending::Late, None),
        fill,
    ];
    for request in handed {
        record.ended(request, None);
    }
    record.written(&journaled(&kept));
    let lines = kept.lines();
    let counted: Vec<_> = lines.iter().map(|line| (line.seq, line.arrival)).collect();
    assert_eq!(
        counted,
        [(0, 1), (1, 2), (2, 3), (3, 1), (4, 1), (5, 1), (6, 4)]
    );
}

/// A line whose sync fails stands appended, and the record takes no line behind it: not the line its turn built
/// beside it, and none of a later turn once a sync would pass again. A record whose journal is not created
/// latches at its first line.
#[test]
fn a_line_that_does_not_sync_latches_the_record_which_takes_no_later_line_and_states_its_cause() {
    let (mut record, kept) = record();
    let create = journaled(&kept);
    let published = |key| ended(Op::Fill, key, Ending::Published, Some(Phase::Data));
    record.ended(published(1), None);
    record.written(&create);
    assert_eq!((kept.lines().len(), record.latched()), (1, None));
    kept.unsynced.set(true);
    record.ended(published(2), None);
    record.ended(published(3), None);
    record.written(&create);
    let cause = "cell-endings.2: Other; the record takes no later line of this tenure";
    assert_eq!(record.latched(), Some(cause));
    kept.unsynced.set(false);
    record.ended(published(4), None);
    record.written(&create);
    let keys: Vec<u64> = kept.lines().iter().map(|line| line.key).collect();
    assert_eq!(keys, [1, 2], "the unsynced line stands and none behind it");
    let (mut uncreated, kept) = self::record();
    uncreated.ended(published(5), None);
    uncreated.written(&|_, _| Err(io::ErrorKind::AlreadyExists.into()));
    let cause = "cell-endings.2: AlreadyExists; the record takes no later line of this tenure";
    assert_eq!(uncreated.latched(), Some(cause));
    assert!(kept.bytes.borrow().is_empty());
}

/// The form, through the record's own file: the reader returns each line as written, tells bytes that a cut left
/// behind the last line feed from a whole line, reads an absent `status`, `phase` or `turn_us` as `null`, and
/// refuses a line that holds a member outside the record's.
#[test]
fn the_reader_takes_each_written_line_refuses_an_unknown_member_and_tells_a_cut_last_line_from_a_whole_one()
 {
    let setup = owner_setup();
    let dir = setup.state.as_path();
    assert_eq!(read(dir, 3), Ok(None), "no record stands");
    let mut record = Record::new(dir, ("run-a", 4), 3, 77);
    let refused = ended(Op::Fill, 9, Ending::Failed(5), Some(Phase::Reserve));
    record.ended(refused, Some(12));
    record.ended(ended(Op::Invalidate, 9, Ending::Acked, None), None);
    record.written(&filed);
    assert_eq!(record.latched(), None);
    let path = dir.join("cell-endings.3");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o600);
    let failed = r#"{"form":1,"run":"run-a","cycle":4,"start":3,"session":77,"seq":0,"op":"fill","key":9,"version":6,"arrival":1,"ending":"failed","status":5,"phase":"reserve","turn_us":12}"#;
    let short = r#"{"form":1,"run":"run-a","cycle":4,"start":3,"session":77,"seq":1,"op":"invalidate","key":9,"version":6,"arrival":1,"ending":"acked""#;
    let acked = format!("{short},\"status\":null,\"phase\":null,\"turn_us\":null}}");
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written, format!("{failed}\n{acked}\n"));
    let whole = read(dir, 3).unwrap().expect("the record");
    let members = |line: &Line| (line.seq, line.status, line.phase.clone(), line.turn_us);
    let read_back: Vec<_> = whole.lines.iter().map(members).collect();
    let reserve = Some("reserve".to_owned());
    assert_eq!(
        (read_back, whole.cut),
        (
            vec![(0, Some(5), reserve, Some(12)), (1, None, None, None)],
            false
        )
    );
    std::fs::write(&path, format!("{written}{{\"form\":1,\"run\"")).unwrap();
    let cut = Read {
        cut: true,
        ..whole.clone()
    };
    assert_eq!(read(dir, 3), Ok(Some(cut)));
    std::fs::write(&path, format!("{short}}}\n")).unwrap();
    let absent = Read {
        lines: vec![whole.lines[1].clone()],
        cut: false,
    };
    assert_eq!(read(dir, 3), Ok(Some(absent)));
    std::fs::write(&path, format!("{short}}}\n{short},\"try\":1}}\n")).unwrap();
    let unknown = "cell-endings.3: line 2 is no line of the record".to_owned();
    assert_eq!(read(dir, 3), Err(unknown));
    let again = filed(dir, "cell-endings.3").err().map(|error| error.kind());
    assert_eq!(again, Some(io::ErrorKind::AlreadyExists));
}

/// The input: `record` arms the record, an unset or an empty variable leaves it off, and another word is
/// refused. A start hands its owner's unit the word only where it is set, and the unit unsets the variable's
/// name beside the crash's three and the arm's, so a word that the service manager holds arms no owner. A start
/// and an owner that are given a refused word end with 2 behind their read of it, ahead of the cell's entry.
#[test]
fn the_word_record_arms_the_record_and_reaches_the_unit_only_where_set_and_another_word_ends_2() {
    let worded = |word: Option<&'static str>| {
        move |name: &str| {
            let set = word.filter(|_| name == "KESTRIKE_CELL_ENDINGS");
            set.map(OsString::from)
        }
    };
    let read = |word| {
        let given = Given::default().recording(&worded(word));
        given.map(|given| given.endings)
    };
    let admitted = [read(None), read(Some("")), read(Some("record"))];
    assert_eq!(admitted, [Ok(false), Ok(false), Ok(true)]);
    for word in ["Record", "record ", "1"] {
        let refused = "KESTRIKE_CELL_ENDINGS: it admits record".to_owned();
        assert_eq!(read(Some(word)), Err(refused), "{word:?}");
    }
    let cycle = Cycle::new();
    let owner = |endings: bool| {
        let given = Given {
            endings,
            ..Given::default()
        };
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        Worded(Cased(binder, given), hold::Armed::Nothing, None)
    };
    let set = ("KESTRIKE_CELL_ENDINGS".to_owned(), "record".to_owned());
    assert_eq!(owner(true).passed(), [set]);
    assert!(owner(false).passed().is_empty());
    let names = [
        "KESTRIKE_CELL_INSTANT",
        "KESTRIKE_CELL_STREAM_ROUNDS",
        "KESTRIKE_CELL_STREAM_PACE_MS",
        "KESTRIKE_CELL_ENDINGS",
        "KESTRIKE_CELL_ARM",
    ];
    assert_eq!(owner(false).read_names(), names);
    let host = Host::system();
    let caller = (own_euid(), (0, &host));
    let records = cycle.records(&cycle.host.0);
    let reads = RefCell::new(Vec::new());
    let refused = worded(Some("on"));
    let looked = |name: &str| {
        reads.borrow_mut().push(name.to_owned());
        refused(name)
    };
    let units = |_: &_| -> Lingering { panic!("a refused word makes no units") };
    let started = start_under(&looked, caller, units, |_, _, _, _, _, _| 7);
    let behind_start = reads.take();
    let owned = owner_under(&looked, caller, &super::commands::ebs, &records);
    assert_eq!((started, owned), (2, 2));
    let read = ["KESTRIKE_CELL_INSTANT", "KESTRIKE_CELL_ENDINGS"];
    assert_eq!(behind_start, read, "the start");
    assert_eq!(*reads.borrow(), read, "the owner");
}
