//! The endings record over plain values: each ending's line, the arrival count, the latch, the form its reader
//! takes, and the input that arms it.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

use super::super::cell::binding::{Binder, Host, RecordStep, SCRIPT, Script, Scripted};
use super::super::cell::commands::{Owner, own_euid};
use super::super::cell::ops::{Op, Request};
use super::commands::{Cased, Worded, owner_under, start_under};
use super::commands_tests::Lingering;
use super::commands_tests::custody::Cycle;
use super::endings::{Ended, Ending, Line, Phase, Read, Record, filed, read, read_within};
use super::hold::{self, Journal};
use super::hold_tests::{Journaled, Kept};
use super::instants::Given;
use crate::bind::authority_tests::owner_setup;
use crate::net::{Status, UploadOutcome};

/// The lines a journal double holds, each whole.
pub(super) fn lines(kept: &Kept) -> Vec<Line> {
    let text = String::from_utf8(kept.bytes.borrow().clone()).unwrap();
    let line = |line| serde_json::from_str(line).unwrap();
    text.lines().map(line).collect()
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

/// One line of the endings record of start `start` of cycle 4 of `made-run-1`, each member written out by hand
/// in the writer's order: the fill of key 3 that a tenure under session 77 published. The cases that lay an
/// endings entry for a reader of its name take their whole row from here.
pub(crate) fn whole_line(start: u64) -> Vec<u8> {
    let tenure =
        format!(r#"{{"form":1,"run":"made-run-1","cycle":4,"start":{start},"session":77,"#);
    let end = r#""seq":0,"op":"fill","key":3,"version":6,"arrival":1,"ending":"published","status":null,"phase":"data","turn_us":null}"#;
    format!("{tenure}{end}\n").into_bytes()
}

/// What the record's own reader takes of the entry of start `start` in `dir`: the count of its whole lines and
/// whether a cut line stands behind them, or `None` where it finds no entry.
pub(crate) fn taken(dir: &Path, start: u64) -> Result<Option<(usize, bool)>, String> {
    read(dir, start).map(|read| read.map(|read| (read.lines.len(), read.cut)))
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
    assert_eq!(Phase::of(false, false, 0), None);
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
    let lines = lines(&kept);
    let counted: Vec<_> = lines.iter().map(|line| (line.seq, line.arrival)).collect();
    assert_eq!(
        counted,
        [(0, 1), (1, 2), (2, 3), (3, 1), (4, 1), (5, 1), (6, 4)]
    );
}

/// A line whose sync fails stands appended, and the record takes no line behind it: not the line its turn built
/// beside it, and none of a later turn once a sync would pass again. A record whose journal is not created
/// latches at its first line and asks for no journal behind it, of a creator that would pass as well.
#[test]
fn a_line_that_does_not_sync_latches_the_record_which_takes_no_later_line_and_states_its_cause() {
    let (mut record, kept) = record();
    let create = journaled(&kept);
    let published = |key| ended(Op::Fill, key, Ending::Published, Some(Phase::Data));
    record.ended(published(1), None);
    record.written(&create);
    assert_eq!((lines(&kept).len(), record.latched()), (1, None));
    kept.unsynced.set(true);
    record.ended(published(2), None);
    record.ended(published(3), None);
    record.written(&create);
    let cause = "cell-endings.2: Other; the record takes no later line of this tenure";
    assert_eq!(record.latched(), Some(cause));
    kept.unsynced.set(false);
    record.ended(published(4), None);
    record.written(&create);
    let keys: Vec<u64> = lines(&kept).iter().map(|line| line.key).collect();
    assert_eq!(keys, [1, 2], "the unsynced line stands and none behind it");
    let (mut uncreated, kept) = self::record();
    uncreated.ended(published(5), None);
    uncreated.written(&|_, _| Err(io::ErrorKind::AlreadyExists.into()));
    let cause = "cell-endings.2: AlreadyExists; the record takes no later line of this tenure";
    assert_eq!(uncreated.latched(), Some(cause));
    let (asked, create) = (Cell::new(0), journaled(&kept));
    uncreated.ended(published(6), None);
    uncreated.written(&|dir, name| {
        asked.set(asked.get() + 1);
        create(dir, name)
    });
    assert_eq!((asked.get(), kept.bytes.borrow().len()), (0, 0));
    assert_eq!(uncreated.latched(), Some(cause));
}

/// A creation, an append or a sync that unwinds latches the record as a failed one does: the unwind ends in
/// the record, the cause names it, and the record asks nothing more of a creator or a journal.
#[test]
fn a_journal_that_unwinds_at_its_creation_its_append_or_its_sync_latches_the_record() {
    struct Unwinding(Rc<Kept>, &'static str, Rc<Cell<u32>>);
    impl Journal for Unwinding {
        fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.2.set(self.2.get() + 1);
            assert!(self.1 != "append", "the journal's append unwinds");
            self.0.bytes.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }

        fn sync(&mut self) -> io::Result<()> {
            self.2.set(self.2.get() + 1);
            assert!(self.1 != "sync", "the journal's sync unwinds");
            Ok(())
        }
    }
    let published = |key| ended(Op::Fill, key, Ending::Published, Some(Phase::Data));
    let cause =
        "cell-endings.2: its journal unwound; the record takes no later line of this tenure";
    for (at, calls, taken) in [("creation", 1, 0), ("append", 2, 0), ("sync", 3, 1)] {
        let (mut record, kept) = record();
        let called = Rc::new(Cell::new(0));
        let create = |_: &Path, _: &str| -> io::Result<Box<dyn Journal>> {
            called.set(called.get() + 1);
            assert!(at != "creation", "the journal's creation unwinds");
            let journal = Unwinding(Rc::clone(&kept), at, Rc::clone(&called));
            Ok(Box::new(journal))
        };
        record.ended(published(1), None);
        record.ended(published(2), None);
        record.written(&create);
        assert_eq!(record.latched(), Some(cause), "{at}");
        record.ended(published(3), None);
        record.written(&create);
        assert_eq!((called.get(), lines(&kept).len()), (calls, taken), "{at}");
    }
}

/// A line whose append ends part way latches the record as a failed sync does. The part the journal took
/// stands with no line feed, the line its turn built beside it and the line of a later turn add no byte, and
/// the reader takes the whole line ahead of it and tells the cut.
#[test]
fn a_line_whose_append_ends_part_way_latches_the_record_and_leaves_a_cut_the_reader_tells() {
    let (mut record, kept) = record();
    let create = journaled(&kept);
    let published = |key| ended(Op::Fill, key, Ending::Published, Some(Phase::Data));
    record.ended(published(1), None);
    record.written(&create);
    let whole = kept.bytes.borrow().len();
    kept.torn.set(Some(9));
    record.ended(published(2), None);
    record.ended(published(3), None);
    record.written(&create);
    let cause = "cell-endings.2: WriteZero; the record takes no later line of this tenure";
    assert_eq!(record.latched(), Some(cause));
    record.ended(published(4), None);
    record.written(&create);
    assert_eq!(record.latched(), Some(cause));
    let bytes = kept.bytes.borrow().clone();
    assert_eq!(
        bytes[whole..],
        br#"{"form":1"#[..],
        "nine bytes of the second line"
    );
    let setup = owner_setup();
    std::fs::write(setup.state.join("cell-endings.2"), &bytes).unwrap();
    let read = read(&setup.state, 2).unwrap().expect("the record");
    let keys: Vec<u64> = read.lines.iter().map(|line| line.key).collect();
    assert_eq!((keys, read.cut), (vec![1], true));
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
    assert_eq!(read(dir, 3), Err(unknown.clone()));
    // A whole line is an object of the members by name: their values in an array, in order, are no line.
    let array = r#"[1,"run-a",4,3,77,0,"fill",9,6,1,"failed",5,"reserve",12]"#;
    std::fs::write(&path, format!(" {failed}\n {array}\n")).unwrap();
    assert_eq!(read(dir, 3), Err(unknown));
    // A record with no whole line stands: an empty file with no cut, a part of its first line with one.
    for (bytes, cut) in [("", false), (&failed[..40], true)] {
        std::fs::write(&path, bytes).unwrap();
        let lines = Vec::new();
        assert_eq!(read(dir, 3), Ok(Some(Read { lines, cut })), "{bytes:?}");
    }
    let again = filed(dir, "cell-endings.3").err().map(|error| error.kind());
    assert_eq!(again, Some(io::ErrorKind::AlreadyExists));
}

/// The record's creation syncs its directory ahead of the first line. Where that sync fails, the created file
/// stands empty and the record is latched, and a later line asks no creator and adds no byte. The scripted
/// failure shows that the step is reached and its error honoured; it shows nothing of a power cut.
#[test]
fn a_creation_whose_directory_sync_fails_latches_the_record_ahead_of_its_first_line() {
    let setup = owner_setup();
    let dir = setup.state.as_path();
    let mut record = Record::new(dir, ("run-a", 4), 7, 77);
    let acked = |key| ended(Op::Invalidate, key, Ending::Acked, None);
    record.ended(acked(1), None);
    let failing = Scripted::Errno(libc::EIO);
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::DirectorySync, failing)],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    record.written(&filed);
    let reached = SCRIPT.take().expect("the script this case set").reached;
    let failed = (RecordStep::DirectorySync, Some(failing));
    assert_eq!(reached.last(), Some(&failed), "the directory's sync");
    let latched = record.latched().unwrap_or_default();
    assert!(latched.starts_with("cell-endings.7: "), "{latched}");
    let asked = Cell::new(0);
    record.ended(acked(2), None);
    record.written(&|dir, name| {
        asked.set(asked.get() + 1);
        filed(dir, name)
    });
    let left = std::fs::read(dir.join("cell-endings.7")).unwrap();
    assert_eq!((asked.get(), left.len()), (0, 0));
}

/// The reader takes a regular file inside its bound and nothing else at the record's name. A link, live or
/// dangling, a directory and a FIFO with no writer each read as an error that names the record, and the reader
/// waits on none of them; an absent name reads as no record. A record of one byte more than the bound is
/// refused, not read as a cut one.
#[test]
fn the_reader_refuses_a_link_a_directory_a_fifo_and_a_record_past_its_bound_and_waits_on_none() {
    let setup = owner_setup();
    let dir = setup.state.as_path();
    let mut record = Record::new(dir, ("run-a", 4), 1, 77);
    record.ended(ended(Op::Invalidate, 9, Ending::Acked, None), None);
    record.written(&filed);
    let whole = read(dir, 1).unwrap().expect("the record");
    let len = std::fs::read(dir.join("cell-endings.1")).unwrap().len();
    assert_eq!(read_within(dir, 1, len), Ok(Some(whole)));
    let past = format!("cell-endings.1 passes {} bytes", len - 1);
    assert_eq!(read_within(dir, 1, len - 1), Err(past));
    std::os::unix::fs::symlink(dir.join("cell-endings.1"), dir.join("cell-endings.2")).unwrap();
    std::os::unix::fs::symlink(dir.join("absent"), dir.join("cell-endings.3")).unwrap();
    std::fs::create_dir(dir.join("cell-endings.4")).unwrap();
    let fifo = std::ffi::CString::new(dir.join("cell-endings.5").to_str().unwrap()).unwrap();
    // SAFETY: `fifo` is a NUL-terminated path that lives across the call, which keeps no pointer to it.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for start in 2..=5 {
        let (answers, answer) = std::sync::mpsc::channel();
        let at = dir.to_path_buf();
        std::thread::spawn(move || drop(answers.send(read(&at, start))));
        let read = answer.recv_timeout(std::time::Duration::from_secs(20));
        let read = read.unwrap_or_else(|_| panic!("the reader waits on cell-endings.{start}"));
        let refused = read.expect_err("no record reads at a name that holds no regular file");
        let named = format!("cell-endings.{start}: ");
        assert!(refused.starts_with(&named), "{refused}");
    }
    assert_eq!(read(dir, 6), Ok(None), "an absent name");
}

/// The road of the word on a cell, which no case without hardware runs to its end, held as text: the start
/// and the owner keep the given words that `Given::recording` and `Given::taking` return, the start hands them to its owner
/// object and the owner to its tenure, and the unit's `Gated` takes the record's creator where those words
/// arm it. This holds the wiring as written and shows no tenure that wrote a file.
#[test]
fn the_start_and_the_owner_carry_the_word_they_read_to_the_unit_s_gated_owner() {
    let unit = include_str!("commands.rs");
    let body = |from: &str| {
        let (_, body) = unit.split_once(from).unwrap();
        body.split_once("\n}\n").unwrap().0
    };
    let kept = concat!(
        "    let crash = match crash.recording(var).and_then(|crash| crash.taking(var)) {\n",
        "        Ok(crash) => crash,\n",
    );
    let (start, owner) = (
        body("pub(crate) fn start_kinded<"),
        body("pub(crate) fn owner_under("),
    );
    let counted = |body: &str, text: &str| body.matches(text).count();
    assert_eq!((counted(start, kept), counted(owner, kept)), (1, 1));
    assert_eq!(counted(start, "kinded(var, binder, word, crash)"), 1);
    let networked = body("\nfn networked(");
    assert_eq!(counted(networked, "worded(var, Cased(binder, crash))"), 1);
    let handed = "served(exercise, given, binder, (records, &crash), armed, clock)";
    assert_eq!(counted(owner, handed), 1);
    let served = body("pub(crate) fn served(");
    assert_eq!(counted(served, "\n            (records, crash),\n"), 1);
    let (_, gated) = unit.split_once("    let gated = Gated {\n").unwrap();
    let (gated, _) = gated.split_once("\n    };\n").unwrap();
    let armed =
        "\n        endings: (crash.endings).then_some(&endings::filed as &endings::Create<'_>),";
    assert!(gated.ends_with(armed), "{gated}");
}

/// The input: `record` arms the record, an unset or an empty variable leaves it off, and another word is
/// refused. A start hands its owner's unit the word only where it is set, and the unit unsets the variable's
/// name beside the crash's five, the capture ceiling's, the arm's and the clock's, so a word that the service
/// manager holds arms no owner. A start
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
        Worded(
            Cased(binder, given),
            hold::Armed::Nothing,
            None,
            super::clock::Provider::Scripted,
        )
    };
    let set = ("KESTRIKE_CELL_ENDINGS".to_owned(), "record".to_owned());
    assert_eq!(owner(true).passed(), [set]);
    assert!(owner(false).passed().is_empty());
    let names = [
        "KESTRIKE_CELL_INSTANT",
        "KESTRIKE_CELL_STREAM_ROUNDS",
        "KESTRIKE_CELL_STREAM_PACE_MS",
        "KESTRIKE_CELL_POINT",
        "KESTRIKE_FIS_TIMEOUT_US",
        "KESTRIKE_CELL_ENDINGS",
        "KESTRIKE_CELL_CEILING",
        "KESTRIKE_CELL_TAKEOVER",
        "KESTRIKE_CELL_ARM",
        "KESTRIKE_CELL_CLOCK",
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
    let read = [
        "KESTRIKE_CELL_INSTANT",
        "KESTRIKE_CELL_POINT",
        "KESTRIKE_FIS_TIMEOUT_US",
        "KESTRIKE_CELL_ENDINGS",
    ];
    assert_eq!(behind_start, read, "the start");
    assert_eq!(*reads.borrow(), read, "the owner");
}
