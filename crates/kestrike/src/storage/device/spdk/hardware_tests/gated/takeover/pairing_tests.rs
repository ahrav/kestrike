//! Cases of the boundary of a takeover on a made mark, and of the check that reads it, over the two simulated rigs of
//! [`hosts_tests`](super::hosts_tests).
//!
//! The simulated device belongs to one thread, so the second host's whole tenure runs inside one turn of the former's
//! owner, and the former's records are whole only behind it. So the check here runs behind both tenures. It reads the
//! answers that the second host's owner gave to one read of each key while it served, through a connection that gives
//! them again.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde_json::{Value, json};

use super::super::super::cell::boundary::{INSTANCE, Silent};
use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{PATTERN, Seen, own_euid, patterned};
use super::super::super::cell::exercise::{Exercise, caused_end_record, record_name};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger, Line};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::super::cell::rules::{Arm, Event, Opening};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::boundary::{
    ASKED, DETACHED, FORMER, LISTED, Listening, SESSION, SUCCESSOR, marking, probing,
};
use super::super::commands::cause;
use super::super::commands_tests::remote;
use super::super::crash::{Timing, checking, filled};
use super::super::crash_tests::{Cycle, tagged};
use super::super::instants::line;
use super::super::owner_tests::shape;
use super::super::successor;
use super::super::successor_tests::successor_record;
use super::fence::Fence;
use super::fence_tests::{Run, ran, standing, without};
use super::form::Form;
use super::hosts_tests::{Plant, Step, stepped};
use super::marked::mark;
use super::records::Pending;
use super::verdict::Taking;
use crate::failover::fresh::tests::own as issued;

/// The cause with which the former of these rigs ends: its Report shows a holder that its own records do not name. The
/// numbers are the tenure's of the session 4294967298, which is generation 1 and the second authority epoch of attempt 1.
const DEPOSED: &str =
    "Exit::Retire(Target { generation: ShardGeneration(1), owner: Host(1), attempts: 1 })";

/// One takeover behind both tenures. `answers` are the second host's to one read of each key, in the keys' order, and
/// `copies` is the directory of the records that the caller carries.
struct Crossing {
    step: Step,
    form: Form,
    answers: Vec<Reply>,
    copies: PathBuf,
}

impl Drop for Crossing {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.copies);
    }
}

/// The carried records of one check and the second host's answers, which a case changes ahead of it.
struct Carried {
    boundary: Value,
    pending: Value,
    open: Value,
    ledger: Vec<u8>,
    answers: Vec<Reply>,
    event: Event,
    seed: u64,
}

/// The exit of a check, the `RESULT` that it printed and the report that it published, null for none.
type Judged = (i32, Option<Value>, Value);

/// The connection of a check behind the tenure that it judges: it gives the answers of that tenure's reads again.
struct Again<'a>(&'a [Reply]);

impl Call for Again<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        assert_eq!(request.op, Op::Get, "no check of a takeover refills a key");
        Ok(self.0[request.key as usize].clone())
    }
}

fn instance_of(step: &Step, role: &str) -> String {
    let (record, _) = successor_record(&step.hosts[1].setup, 1);
    record[role]["instance"].as_str().unwrap().to_owned()
}

impl Crossing {
    /// The two tenures with the former's end record, as its owner's command writes one, and with no boundary yet.
    fn unmarked(form: Form, plant: Plant) -> Self {
        let answers = Mutex::new(Vec::new());
        let step = stepped(form, plant, &|exercise, _| {
            let mut call = remote(&exercise.base.state).unwrap();
            let (pattern, _) = exercise.loaded().unwrap();
            let read = |key| Request {
                op: Op::Get,
                key,
                version: 0,
                class: pattern.class(key),
            };
            let read = (0..exercise.keys).map(|key| call.call(read(key)).unwrap());
            *answers.lock().unwrap() = read.collect();
        });
        let exits = step.lines.each_ref().map(|(exit, _)| *exit);
        assert_eq!(exits, [0; 4], "{:?}", step.lines);
        let base = crate::bind::fixture::temp_base();
        let crossing = Self {
            step,
            form,
            answers: answers.into_inner().unwrap(),
            copies: crate::scratch::own_dir(&base, "gated-pair", 0o700),
        };
        crossing.ends(crossing.cause().as_str());
        crossing
    }

    /// The takeover with the former's `mark` and `probe` behind it, where nobody listens.
    fn new(form: Form, plant: Plant) -> Self {
        let crossing = Self::unmarked(form, plant);
        let (exit, out) = crossing.marks();
        assert_eq!(exit, 0, "{out}");
        assert_eq!(crossing.probes().0, 0);
        crossing
    }

    fn former(&self) -> &Cycle {
        &self.step.hosts[0]
    }

    fn second(&self) -> &Cycle {
        &self.step.hosts[1]
    }

    /// The cause that the former's owner states in its end record.
    fn cause(&self) -> String {
        cause(self.step.tenures[0].ended.as_deref(), None, false).expect("a cause")
    }

    fn ends(&self, cause: &str) {
        let (dir, base) = (self.former().dir(), self.former().base());
        let record = caused_end_record(base, 1, cause).unwrap();
        state::publish(dir, &record_name("end", 1), record.as_bytes()).unwrap();
    }

    fn boundary(&self) -> Option<Value> {
        standing(self.former().dir(), "boundary", 1)
    }

    /// `marks_by` runs `mark` on the former's host under the form `form` with `more` beside the two instance IDs, or with no
    /// word as behind a detach.
    fn marks_by(
        &self,
        (form, more): (Option<Form>, &[(&str, &str)]),
        (listening, timing): (Listening<'_>, Timing<'_>),
    ) -> Run {
        let [former, successor] = ["former", "successor"].map(|role| instance_of(&self.step, role));
        INSTANCE.set(Some(former.clone()));
        let given = [(FORMER, former.as_str()), (SUCCESSOR, successor.as_str())];
        let words: HashMap<String, OsString> = (given.iter().chain(more))
            .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value.into()))
            .collect();
        let var = |name: &str| words.get(name).cloned();
        let of = (issued(), shape().bytes);
        let exercise = &self.former().exercise;
        let mut out = Vec::new();
        let exit = match form {
            Some(form) => {
                let by = ((own_euid(), form), of);
                mark(&var, exercise, by, (listening, timing), &mut out)
            }
            None => {
                let seen = (SystemTime::now(), listening);
                marking(&var, exercise, own_euid(), seen, &mut out)
            }
        };
        (exit, String::from_utf8(out).unwrap())
    }

    /// `mark` in the cycle's form, behind the former's end record, where nobody listens.
    fn marks(&self) -> Run {
        self.marks_as(Some(self.form), &[])
    }

    fn marks_as(&self, form: Option<Form>, more: &[(&str, &str)]) -> Run {
        let mut pause = |_| panic!("the former's end record stands");
        let seen = (&|_: &Path| Ok(false), (&mut clock_us, &mut pause));
        self.marks_by((form, more), (seen.0, (seen.1.0, seen.1.1)))
    }

    /// `probes` runs `probe` on the former's host, where nobody listens.
    fn probes(&self) -> Run {
        self.probes_as(Some(self.form), None)
    }

    /// `probes_as` has the former's owner answer the two asks with `replies`, or nobody listen, under the word `form`.
    fn probes_as(&self, form: Option<Form>, replies: Option<[Replied; 2]>) -> Run {
        INSTANCE.set(Some(instance_of(&self.step, "former")));
        let (_, record) = successor_record(&self.second().setup, 1);
        let session = record.session.unwrap().to_string();
        let var = |name: &str| match name.strip_prefix("KESTRIKE_CELL_")? {
            SESSION => Some(session.as_str().into()),
            "TAKEOVER" => Some(form?.word().into()),
            _ => None,
        };
        let listens = replies.is_some();
        let listening = |_: &Path| Ok(listens);
        let connect = |_: &Exercise, _: &Pattern, opening: &Opening| {
            let session = opening.session.unwrap();
            Ok(Owner(session, replies.unwrap().to_vec()))
        };
        let mut out = Vec::new();
        let exercise = &self.former().exercise;
        let seams = (&listening as Listening<'_>, connect);
        let exit = probing(&var, exercise, own_euid(), seams, &mut out);
        (exit, String::from_utf8(out).unwrap())
    }
}

/// An owner of the former's session that gives its replies in their order.
struct Owner(u64, Vec<Replied>);

impl Call for Owner {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.0,
            replied: self.1.remove(0),
        })
    }
}

impl Crossing {
    /// The former's records as they stand on its host now, with the second host's answers.
    fn carried(&self) -> Carried {
        let dir = self.former().dir();
        let record = |kind: &str| standing(dir, kind, 1).unwrap_or_else(|| panic!("no {kind}"));
        Carried {
            boundary: record("boundary"),
            pending: record("pending"),
            open: record("open"),
            ledger: std::fs::read(dir.join(LEDGER)).unwrap(),
            answers: self.answers.clone(),
            event: Event::Successor,
            seed: self.second().exercise.seed,
        }
    }

    /// `checks` runs the check on the second host over the carried records as `change` leaves them. The word gives the first
    /// host's pair, as the check's command does, and each copy but the pending record's has a name of the case's own. The
    /// second host's owner states the seed that the check is given.
    fn checks(&self, change: impl FnOnce(&mut Carried)) -> Judged {
        let mut carried = self.carried();
        change(&mut carried);
        let seed = carried.seed;
        let seeded = |text: &str| changing(text, |record| record["seed"] = seed.into());
        without(self.second().dir(), ("gated", 1), &seeded, || {
            self.checked(carried)
        })
    }

    fn checked(&self, carried: Carried) -> Judged {
        INSTANCE.set(Some(instance_of(&self.step, "successor")));
        let pending: Pending = serde_json::from_value(carried.pending).unwrap();
        let laid = |name: &str, bytes: &[u8]| {
            let path = self.copies.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        laid("cell-pending.1", line(&pending).as_bytes());
        let record = |record: &Value| format!("{record}\n");
        let peer = (
            laid("open", record(&carried.open).as_bytes()),
            laid(LEDGER, &carried.ledger),
        );
        let boundary = laid("boundary", record(&carried.boundary).as_bytes());
        // The command takes the three copies with the event `successor` alone.
        let paired = carried.event == Event::Successor;
        let exercise = Exercise {
            event: carried.event,
            arm: Arm::Event,
            peer: paired.then_some(peer),
            boundary: paired.then_some(boundary),
            seed: carried.seed,
            ..self.second().exercise.clone()
        };
        let taking = Taking {
            form: self.form,
            bound: shape().bytes,
            own: issued(),
        };
        // A check leaves its report and an empty ledger under the seed that it was given.
        let dir = self.second().dir();
        for name in [record_name("check", 1).as_str(), LEDGER] {
            let _ = std::fs::remove_file(dir.join(name));
        }
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok(Again(&carried.answers));
        let seams = (|_: &Path| Ok(true), connect);
        let mut out = Vec::new();
        let by = (own_euid(), Some(taking));
        let exit = checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
        let out = String::from_utf8(out).unwrap();
        let result = tagged(&out, "RESULT");
        assert_eq!(result.is_some(), exit == 0, "{out}");
        let report = standing(dir, "check", 1).unwrap_or(Value::Null);
        (exit, result, report)
    }

    /// `changed` is [`checks`](Self::checks) while the second host's record of `kind` stands as `change` leaves it.
    fn changed(&self, kind: &str, change: &dyn Fn(&str) -> Option<String>) -> Judged {
        without(self.second().dir(), (kind, 1), change, || {
            self.checks(|_| {})
        })
    }

    /// The rows of the former's ledger.
    fn rows(&self) -> Ledger {
        let header = self.former().exercise.header();
        let text = std::fs::read_to_string(self.former().dir().join(LEDGER)).unwrap();
        Ledger::parse(&text, Some(&header)).unwrap()
    }

    fn acts(&self) -> (Pattern, Vec<Act>) {
        let (pattern, _) = self.former().exercise.loaded().unwrap();
        let acts = pattern.acts();
        (pattern, acts)
    }
}

/// The rule that a verdict fails by, `pass` for one that holds, and the reason of no result behind `none: `.
fn told((exit, result, report): &Judged) -> String {
    match result {
        Some(result) => {
            assert_eq!((*exit, &report["result"]), (0, result));
            match result["ok"] == true {
                true => "pass".to_owned(),
                false => result["reason_code"].as_str().unwrap().to_owned(),
            }
        }
        None if report.is_null() => format!("exit {exit}"),
        None => format!("none: {}", report["no_result"].as_str().unwrap()),
    }
}

fn withheld(judged: &Judged, why: &str) {
    let told = told(judged);
    assert!(told.starts_with("none: ") && told.contains(why), "{told}");
    assert_eq!(judged.0, 1);
}

fn digits(digit: &str) -> String {
    digit.repeat(64)
}

/// `changing` is the record `text` as `change` leaves it, in its canonical form where its members stand sorted.
fn changing(text: &str, change: impl FnOnce(&mut Value)) -> Option<String> {
    let mut record = serde_json::from_str(text).unwrap();
    change(&mut record);
    Some(format!("{record}\n"))
}

/// `mark` decides each of its rules ahead of the record. A stream that ended with every write landed met no preempt, a
/// record with no one reading of the ledger bounds nothing, and in the form `refused` a late record that is missing, is
/// no late attempt or holds a command that the device took gives no boundary; the last stays the finding of `late`. A
/// ledger that lost a row of the reading gives none either. So does another word than the start's, a word of a detach, and
/// no word over an armed start, whose mark would name a detach. Each leaves no entry, so the whole records
/// give one behind all of them. A second `mark` and a second `probe` are refused, and so is a `probe` under another word.
#[test]
fn mark_refuses_each_record_of_the_former_that_bounds_no_takeover_and_leaves_no_entry() {
    let crossing = Crossing::unmarked(Form::Refused, Plant::Aborts);
    let dir = crossing.former().dir();
    let refused = |exit: i32, ran: Run, what: &str| {
        assert_eq!(ran, (exit, String::new()), "{what}");
        assert_eq!(crossing.boundary(), None, "{what}");
    };
    let pending = |text: &str, change: &dyn Fn(&mut Value)| {
        let changed = changing(text, change)?;
        let record: Pending = serde_json::from_str(&changed).unwrap();
        Some(line(&record))
    };
    type Change = fn(&mut Value);
    let landed: Change = |record| {
        let count = record["ended"]["submitted"].clone();
        record["ended"]["terminals"] = json!([{"status": {"nvme": 0}, "count": count}]);
    };
    let rows: [(&str, Change); 6] = [
        ("every write landed", landed),
        ("no one reading", |record| record["ledger"] = Value::Null),
        ("no member ledger", |record| {
            record.as_object_mut().unwrap().remove("ledger");
        }),
        ("no four writes together", |record| {
            record["together"] = false.into();
        }),
        ("another start record", |record| {
            record["started"] = digits("0").into();
        }),
        ("another reading", |record| {
            record["ledger"]["sha256"] = digits("0").into();
        }),
    ];
    for (what, change) in rows {
        let changed = |text: &str| pending(text, &change);
        let ran = without(dir, ("pending", 1), &changed, || crossing.marks());
        refused(1, ran, what);
    }
    refused(
        1,
        without(dir, ("pending", 1), &|_| None, || crossing.marks()),
        "no pending record",
    );

    let late = |change: &dyn Fn(&mut super::late::Late)| {
        let changed = |text: &str| {
            let mut record = serde_json::from_str(text).unwrap();
            change(&mut record);
            Some(line(&record))
        };
        without(dir, ("late", 1), &changed, || crossing.marks())
    };
    refused(
        1,
        without(dir, ("late", 1), &|_| None, || crossing.marks()),
        "no late record",
    );
    let absent = late(&|record| record.extents[2].read = None);
    refused(1, absent, "a late record with no read of an extent");
    let landed = super::records::Raw::Nvme(0);
    let taken = late(&|record| {
        record.extents[1].write.as_mut().unwrap().terminal = landed.into();
    });
    refused(1, taken, "a late write that the device accepted");

    let ledger = std::fs::read(dir.join(LEDGER)).unwrap();
    let rows = &ledger[..ledger.len() - 1];
    let cut = rows.iter().rposition(|byte| *byte == b'\n').unwrap() + 1;
    std::fs::write(dir.join(LEDGER), &ledger[..cut]).unwrap();
    refused(1, crossing.marks(), "a ledger that lost a row");
    std::fs::write(dir.join(LEDGER), &ledger).unwrap();

    let own = crossing.marks_as(Some(Form::Own), &[]);
    refused(2, own, "the word self");
    let other = crossing.marks_as(Some(Form::Foreign), &[]);
    refused(2, other, "another form than the start's");
    let detach = [
        (ASKED, "2026-12-30T10:00:00Z"),
        (DETACHED, "2026-12-30T10:00:01Z"),
        (LISTED[0], "2026-12-30T10:05:01Z"),
        (LISTED[1], "2026-12-30T10:10:01Z"),
    ];
    for word in detach {
        let worded = crossing.marks_as(Some(Form::Refused), &[word]);
        refused(2, worded, word.0);
    }
    let unarmed = crossing.marks_as(None, &detach);
    refused(2, unarmed, "a detach's mark over an armed start");

    assert_eq!(crossing.marks().0, 0, "the whole records");
    let marked = crossing.boundary();
    assert_eq!(crossing.marks(), (2, String::new()), "a second mark");
    assert_eq!(crossing.boundary(), marked);
    for form in [None, Some(Form::Foreign)] {
        assert_eq!(
            crossing.probes_as(form, None),
            (2, String::new()),
            "{form:?}"
        );
        assert_eq!(crossing.boundary(), marked, "{form:?}");
    }
    assert_eq!(crossing.probes().0, 0);
    let probed = crossing.boundary();
    assert_eq!(crossing.probes(), (2, String::new()), "a second probe");
    assert_eq!(crossing.boundary(), probed);
}

/// `mark` waits for the former's end record inside the command's limit and looks for a listener behind it. A look ahead
/// of the wait would state an owner that listens still, and the record's silence would then read `check:6-silent`. Where no
/// end comes, `mark` states none at the limit; `probe` states the one that stands by then, and the check judges the cycle
/// by it.
#[test]
fn mark_waits_for_the_former_s_end_ahead_of_its_look_and_states_none_at_its_limit() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let (end, cause) = (dir.join(record_name("end", 1)), crossing.cause());
    let limit_us = crossing.former().base().limit_s * 1_000_000;
    let waits = |comes: bool| {
        std::fs::remove_file(&end).unwrap();
        let (now, pauses) = (Cell::new(1_000_u64), Cell::new(0));
        let mut clock = || Some(now.get());
        let mut pause = |_| {
            pauses.set(pauses.get() + 1);
            now.set(now.get() + limit_us / 4);
            if comes && pauses.get() == 3 {
                crossing.ends(&cause);
            }
        };
        let listening = |_: &Path| Ok(!end.exists());
        let seen = (
            &listening as Listening<'_>,
            (&mut clock as _, &mut pause as _),
        );
        let (exit, _) = crossing.marks_by((Some(crossing.form), &[]), seen);
        (exit, pauses.get(), crossing.boundary().unwrap())
    };
    let (exit, pauses, marked) = waits(true);
    assert_eq!((exit, pauses), (0, 3), "the end came at the third pause");
    let stated = (&marked["former_end"]["cause"], &marked["listened"]);
    assert_eq!(stated, (&json!(cause), &json!(false)));

    std::fs::remove_file(dir.join(record_name("boundary", 1))).unwrap();
    let (exit, pauses, marked) = waits(false);
    assert_eq!(exit, 0);
    assert!((4..=5).contains(&pauses), "the limit: {pauses}");
    let stated = (&marked["former_end"], &marked["listened"]);
    assert_eq!(stated, (&Value::Null, &json!(true)));
    crossing.ends(&cause);
    assert_eq!(crossing.probes().0, 0);
    let probed = crossing.boundary().unwrap();
    assert_eq!(probed["former_end"]["cause"], json!(cause));
    let silent = crossing.checks(|_| {});
    assert_eq!(told(&silent), "check:6-silent", "an owner listened at mark");
}

/// A row behind the reading that `pending` stated counts as behind the boundary, also where it stands ahead of `mark`,
/// and `probe` closes the ledger with it: a copy taken ahead of `probe` does not fit the record. The row fails the cycle as `check:6` also where the second host
/// left no readback: that reason withholds a pass and hides no acknowledgment of the former.
#[test]
fn a_row_of_the_former_behind_the_pending_answer_fails_the_cycle_and_an_early_copy_does_not_fit() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let (exercise, dir) = (&crossing.former().exercise, crossing.former().dir());
    let read = std::fs::read(dir.join(LEDGER)).unwrap();
    let (ledger, book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
    let session = ledger.lines.last().unwrap().session;
    let rows = filled(&ledger);
    drop(book);
    let appended = |(key, version)| {
        let (_, mut book) = Book::open(dir, &exercise.header()).unwrap().unwrap();
        book.append(Op::Fill, key, version, session).unwrap();
    };
    appended(rows[0]);
    assert_eq!(crossing.marks().0, 0);
    let early = std::fs::read(dir.join(LEDGER)).unwrap();
    appended(rows[1]);
    assert_eq!(crossing.probes().0, 0);
    let record = crossing.boundary().unwrap();
    let last = ledger.lines.len() as u64 - 1;
    assert_eq!(record["last_seq"], json!(last), "the reading's last row");
    let whole = std::fs::read(dir.join(LEDGER)).unwrap();
    let reading = |bytes: &[u8]| json!({"bytes": bytes.len(), "sha256": sha256_of(bytes)});
    assert_eq!(
        (&record["pending"], &record["ledger"]),
        (&reading(&read), &reading(&whole))
    );
    assert_eq!(told(&crossing.checks(|_| {})), "check:6");
    let copied = crossing.checks(|carried| carried.ledger = early);
    assert_eq!(told(&copied), "exit 2", "a copy ahead of probe");
    let unread = crossing.changed("readback", &|_| None);
    assert_eq!(told(&unread), "check:6", "with no readback");
    let refused = unread.2["refused"].as_str().unwrap();
    assert!(refused.contains("cell-readback.1"), "{refused}");
}

/// The former is judged by what it said behind the boundary. An acknowledged fill, a hit or a mismatched get is
/// `check:6`, two other replies pass, and fewer than two with no word of silence are no record. A silent former passes
/// where it had ended, nobody listened at `mark` and its end's cause is one that the loss of its registration gives, alone
/// or with one word of the driver's kind: the request to retire the volume with its own tenure in it, or the withdrawal
/// beside a refused write of its stream, which a withdrawn store client would lack. Every other cause is
/// `check:6-silent`: that of another tenure, the word for a later tenure in the former's own store, the loss of its
/// device, a requested stop and an end with no cause among them.
#[test]
fn the_former_is_judged_by_its_replies_or_by_an_end_that_the_loss_of_its_registration_gives() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    assert_eq!(crossing.cause(), DEPOSED);
    assert_eq!(crossing.marks().0, 0);
    let dir = crossing.former().dir();
    let marked = |_: &str| Some(format!("{}\n", crossing.boundary().unwrap()));
    without(dir, ("boundary", 1), &marked, || {
        let (exit, _) =
            crossing.probes_as(Some(crossing.form), Some([Replied::Refused, Replied::Miss]));
        let record = crossing.boundary().unwrap();
        assert_eq!((exit, record.get("silent")), (0, None));
        assert_eq!(record["former_end"]["cause"], json!(DEPOSED));
        let judged = crossing.checks(|_| {});
        assert_eq!(told(&judged), "pass");
        let replies = json!([["fill", "refused"], ["get", "miss"]]);
        let former = json!({"judged": "answered", "replies": replies});
        assert_eq!(judged.1.unwrap()["former"], former);
    });
    assert_eq!(crossing.probes().0, 0);

    let replied = |replies: Value| {
        let judged = crossing.checks(|carried| {
            carried.boundary.as_object_mut().unwrap().remove("silent");
            carried.boundary["replies"] = replies;
        });
        told(&judged)
    };
    for (fill, get, expected) in [
        ("refused", "miss", "pass"),
        ("error", "error", "pass"),
        ("acked", "miss", "check:6"),
        ("refused", "hit", "check:6"),
        ("refused", "mismatched", "check:6"),
        ("refused", "acked", "exit 2"),
    ] {
        let judged = replied(json!([["fill", fill], ["get", get]]));
        assert_eq!(judged, expected, "{fill} {get}");
    }
    assert_eq!(replied(json!([["fill", "refused"]])), "exit 2", "one reply");

    let ended = |cause: Value| {
        told(&crossing.checks(|carried| {
            carried.boundary["former_end"]["cause"] = cause;
        }))
    };
    let word = DEPOSED;
    for kind in ["Reset", "Abort", "QueueDelete", "DeviceRequest"] {
        assert_eq!(ended(format!("{word}: {kind}").into()), "pass", "{kind}");
    }
    for cause in [
        Value::Null,
        "Exit::Deposed".into(),
        word.replace("attempts: 1", "attempts: 2").into(),
        word.replace("Generation(1)", "Generation(2)").into(),
        word.replace("Host(1)", "Host(2)").into(),
        "Exit::Rerun(RecordedHolder)".into(),
        "Exit::Rerun(ControllerEvent): DeviceRequest".into(),
        format!("{word}; a stop was requested").into(),
        format!("{word}: Reset; a stop was requested").into(),
        format!("{word}: Reset: Reset").into(),
        format!("{word}: Other").into(),
        format!("clock, {word}").into(),
        format!("{word}Reset").into(),
    ] {
        assert_eq!(ended(cause.clone()), "check:6-silent", "{cause}");
    }
    let withdrawn = "Exit::Rerun(Withdrawn)";
    for (word, conflicts, expected) in [
        (withdrawn, true, "pass"),
        ("Exit::Rerun(Withdrawn): Reset", true, "pass"),
        (
            "Exit::Rerun(Withdrawn); a stop was requested",
            true,
            "check:6-silent",
        ),
        (withdrawn, false, "check:6-silent"),
        (DEPOSED, false, "pass"),
    ] {
        let judged = crossing.checks(|carried| {
            carried.boundary["former_end"]["cause"] = word.into();
            if !conflicts {
                let ended = json!({"submitted": 9, "terminals": [{"status": {"nvme": 0}, "count": 8}], "outstanding": 1});
                carried.pending["ended"] = ended;
            }
        });
        assert_eq!(told(&judged), expected, "{word}, refused: {conflicts}");
    }
    type Change = fn(&mut Value);
    let silences: [Change; 4] = [
        |record| record["former_end"] = Value::Null,
        |record| record["listened"] = true.into(),
        |record| record["silent"] = Silent::Unanswered.word().into(),
        |record| record["replies"] = json!([["fill", "refused"]]),
    ];
    for (row, change) in silences.into_iter().enumerate() {
        let judged = crossing.checks(|carried| change(&mut carried.boundary));
        assert_eq!(told(&judged), "check:6-silent", "{row}");
    }
}

/// A command of the former's cache is out at the preempt and gets the device's refusal ahead of any Report. The status
/// withdraws the authority with no request to retire the volume, so the tenure ends with the other cause. The cycle passes
/// by it, since the former's stream holds a refused write as well.
#[test]
fn a_former_whose_cache_met_the_refusal_ahead_of_a_report_ends_withdrawn_and_passes() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::ACacheWriteIsOut);
    assert_eq!(crossing.cause(), "Exit::Rerun(Withdrawn)");
    assert_eq!((crossing.marks().0, crossing.probes().0), (0, 0));
    let judged = crossing.checks(|_| {});
    assert_eq!(told(&judged), "pass", "{}", judged.2);
}

/// Behind a fence that shows no takeover of the former the cycle is no result, and the reason names the command that the
/// device refused. So is one whose start's record states no former, and one with no fence. No finding of the former's side
/// is told there: with no preempt granted, the former's later acknowledgments are its own.
#[test]
fn a_cycle_with_no_granted_preempt_of_the_former_is_no_result() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let refused = |text: &str| {
        let mut fence: Value = serde_json::from_str(text).unwrap();
        assert_eq!(fence["commands"][2]["kind"], "preempt-and-abort");
        fence["commands"][2]["status"] = json!({"nvme": 0x83 << 1});
        Some(line(&serde_json::from_value::<Fence>(fence).unwrap()))
    };
    let named = "its command 3, PreemptAndAbort, ended with";
    withheld(&crossing.changed("fence", &refused), named);
    let behind = without(crossing.second().dir(), ("fence", 1), &refused, || {
        crossing.checks(|carried| {
            carried.boundary.as_object_mut().unwrap().remove("silent");
            carried.boundary["replies"] = json!([["fill", "acked"], ["get", "miss"]]);
        })
    });
    withheld(&behind, named);
    withheld(
        &crossing.changed("fence", &|_| None),
        "cell-fence.1 does not stand",
    );
    let unnamed = |text: &str| changing(text, |record| record["former"]["pair"] = Value::Null);
    withheld(
        &crossing.changed("successor", &unnamed),
        "cell-successor.1: ",
    );
    assert_eq!(told(&crossing.checks(|_| {})), "pass");
}

/// The boundary's former and the pair's are one start of one host. Another host, session, ordinal or start record on one
/// side fails the cycle as `check:former`, whichever of the carried records states it, also with no readback. Two launches
/// of one ordinal and one session differ by the start record alone. A boundary of the other form, one that names a detach
/// and one whose `pending` or `last_seq` is not what the peer's ledger opens with are inputs that no check takes.
#[test]
fn a_boundary_of_another_start_or_form_or_of_other_bytes_judges_no_former() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    type Change = fn(&mut Carried);
    let rows: [(&str, Change); 9] = [
        ("the host", |all| {
            all.boundary["former"]["cell"] = "i-00000000000000001".into();
        }),
        ("the session", |all| {
            let session = all.boundary["former"]["session"].as_u64().unwrap();
            all.boundary["former"]["session"] = (session + 2).into();
        }),
        ("the ordinal", |all| {
            all.boundary["former"]["ordinal"] = 2.into()
        }),
        ("the start record", |all| {
            all.boundary["former"]["started"] = digits("0").into();
        }),
        ("the open's ordinal", |all| all.open["ordinal"] = 2.into()),
        ("the stream's ordinal", |all| {
            all.pending["ordinal"] = 2.into()
        }),
        ("the stream's start record", |all| {
            all.pending["started"] = digits("0").into();
        }),
        ("the stream's session", |all| {
            all.pending["session"] = 2.into();
        }),
        ("beside another reading of the stream", |all| {
            all.boundary["former"]["ordinal"] = 2.into();
            all.pending["ledger"]["sha256"] = digits("0").into();
        }),
    ];
    for (what, change) in rows {
        assert_eq!(told(&crossing.checks(change)), "check:former", "{what}");
    }
    let unread = without(crossing.second().dir(), ("readback", 1), &|_| None, || {
        crossing.checks(|all| all.boundary["former"]["ordinal"] = 2.into())
    });
    assert_eq!(told(&unread), "check:former", "with no readback");

    let ledger = crossing.rows();
    let ahead = ledger.lines[ledger.lines.len() - 2];
    let last = |record: &mut Value| {
        record["last_seq"] = ahead.seq.into();
        record["last_acknowledged"]["seq"] = ahead.seq.into();
        record["last_acknowledged"]["key"] = ahead.key.into();
        let inside =
            (ledger.lines.iter()).filter(|line| line.op == Op::Invalidate && line.seq <= ahead.seq);
        let inside = inside.map(|line| json!([line.key, line.version]));
        record["invalidated"] = inside.collect();
    };
    let judged = crossing.checks(|all| last(&mut all.boundary));
    assert_eq!(
        told(&judged),
        "exit 2",
        "a last_seq ahead of the reading's last row"
    );
    let inputs: [(&str, Change); 5] = [
        ("other bytes", |all| {
            all.boundary["pending"]["sha256"] = digits("0").into();
        }),
        ("a longer opening", |all| {
            let bytes = all.ledger.len() as u64 + 1;
            all.boundary["pending"]["bytes"] = bytes.into();
        }),
        ("another closed ledger", |all| {
            all.boundary["ledger"]["sha256"] = digits("0").into();
        }),
        ("the other form", |all| {
            assert_eq!(all.boundary["form"], "foreign");
            all.boundary["form"] = "refused".into();
        }),
        ("a record that names a detach", |all| {
            let record = all.boundary.as_object_mut().unwrap();
            let own = ["form", "pending"].map(|member| record.remove(member));
            assert!(own.iter().all(Option::is_some));
            record["former"]
                .as_object_mut()
                .unwrap()
                .retain(|member, _| ["cell", "session"].contains(&member.as_str()));
            record["excluded_by"] = "listing".into();
            record["limits"] = json!([
                "store-carried",
                "zone-loop-played",
                "one-store-writer",
                "no-invalidation-asked",
                "no-write-ruled-out",
                "ended-former-unasked",
            ]);
            for (member, at) in [
                ("asked", json!("2026-12-24T09:59:58Z")),
                ("detached", json!("2026-12-24T10:00:00Z")),
                (
                    "at",
                    json!(["2026-12-24T10:05:00Z", "2026-12-24T10:10:00Z"]),
                ),
                ("marked", json!("2026-12-24T10:10:05Z")),
            ] {
                record.insert(member.to_owned(), at);
            }
        }),
    ];
    for (what, change) in inputs {
        assert_eq!(told(&crossing.checks(change)), "exit 2", "{what}");
    }
    let other = |all: &mut Carried| all.pending["ledger"]["sha256"] = digits("0").into();
    withheld(&crossing.checks(other), "another reading of its ledger");
}

/// Another event than `successor` judges no takeover of these forms, and its command takes no peer. With no pattern record
/// of the second host the standing check refuses the cycle first, by its own rule. With one it judges the former's keys by
/// the second host's empty ledger, and that failure is none of the takeover's: no result, by the rule on the event.
#[test]
fn another_event_than_successor_gives_no_result_whatever_the_standing_rules_say() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let plain = || crossing.checks(|all| all.event = Event::Plain);
    assert_eq!(told(&plain()), "exit 2", "no pattern record");
    let exercise = &crossing.second().exercise;
    let workload = exercise.snapshot().unwrap();
    let (record, stands) = patterned(exercise, &workload).unwrap();
    assert!(!stands, "the second host filled nothing");
    state::publish(crossing.second().dir(), PATTERN, record.as_bytes()).unwrap();
    withheld(&plain(), "KESTRIKE_CELL_EVENT is not successor");
}

/// The two hosts' records name the same four extents, or the second host read blocks that the former never wrote: no
/// result. The second host's checks are held as behind a restart: no verdict that holds without its readback record, and
/// an unequal extent fails one.
#[test]
fn the_two_hosts_name_one_set_of_extents_and_the_second_reads_them_again() {
    let crossing = Crossing::new(Form::Refused, Plant::Aborts);
    type Change = fn(&mut Value);
    let sets: [Change; 3] = [
        |extents| {
            for extent in extents.as_array_mut().unwrap() {
                *extent = json!([0, 1].map(|at| extent[at].as_u64().unwrap() - 16_384));
            }
        },
        |extents| extents.as_array_mut().unwrap().swap(1, 2),
        |extents| drop(extents.as_array_mut().unwrap().pop()),
    ];
    for change in sets {
        let judged = crossing.checks(|all| change(&mut all.pending["extents"]));
        withheld(&judged, "name other extents");
    }
    withheld(&crossing.changed("readback", &|_| None), "cell-readback.1");
    let unequal = |text: &str| Some(text.replacen("\"equal\":true", "\"equal\":false", 1));
    for kind in ["overwrite", "readback"] {
        let judged = crossing.changed(kind, &unequal);
        assert_eq!(told(&judged), format!("check:{kind}"));
    }
}

/// Each key whose last row inside the boundary is a fill answers a hit, or the cycle reads `check:missed-fill` and names
/// the key, also with no readback. The standing rules excuse the key of the first act that the former's ledger lacks,
/// since that act can have taken effect with no acknowledgment. The result names an excused key, and the check takes no
/// such excuse for one that the boundary rests on: the key of its last row, and the one that `probe` asks for. A ledger
/// cut ahead of each invalidation of a pattern gives both kinds where the pattern invalidates its first key.
#[test]
fn a_filled_key_of_the_former_that_misses_fails_the_cycle_and_no_key_of_the_boundary_is_excused() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let (pattern, _) = crossing.acts();
    let keys = crossing.former().exercise.keys;
    let misses = |all: &mut Carried, key: u64| all.answers[key as usize].replied = Replied::Miss;
    for key in (0..keys).filter(|key| pattern.fate(*key) != Fate::Invalidated) {
        let judged = crossing.checks(|all| misses(all, key));
        assert_eq!(told(&judged), "check:missed-fill", "{key}");
        let missed = &judged.1.unwrap()["inherited"]["missed"];
        assert_eq!(*missed, json!([key]));
        let unread = without(crossing.second().dir(), ("readback", 1), &|_| None, || {
            crossing.checks(|all| misses(all, key))
        });
        assert_eq!(told(&unread), "check:missed-fill", "{key}");
    }

    let seeded = |seed: u64| {
        let exercise = Exercise {
            seed,
            ..crossing.former().exercise.clone()
        };
        (exercise.header(), exercise.loaded().unwrap().0)
    };
    let first_goes = |seed: &u64| seeded(*seed).1.fate(0) != Fate::Once;
    let seed = (1..).find(first_goes).unwrap();
    let (header, pattern) = seeded(seed);
    let acts = pattern.acts();
    let session = crossing.rows().lines[0].session;
    let row = |(seq, act): (u64, &Act)| {
        let (op, key, version) = (act.op, act.key, act.version);
        let line = Line {
            seq,
            op,
            key,
            version,
            session,
        };
        serde_json::to_string(&line).unwrap()
    };
    let mut told_of = [Vec::new(), Vec::new()];
    for at in (keys as usize)..acts.len() {
        let (lacks, rows) = (acts[at], &acts[..at]);
        if lacks.op != Op::Invalidate {
            continue;
        }
        let mut ledger = serde_json::to_string(&header).unwrap() + "\n";
        for text in (0..).zip(rows).map(row) {
            ledger = ledger + &text + "\n";
        }
        let ledger = ledger.into_bytes();
        let held = |key: u64| rows.iter().rfind(|act| act.key == key).copied();
        let filled = |key: &u64| held(*key).filter(|act| act.op == Op::Fill).is_some();
        let asked = (0..keys)
            .filter(filled)
            .min_by_key(|key| rows.iter().rposition(|act| act.key == *key));
        let rests = asked == Some(lacks.key) || rows[at - 1].key == lacks.key;
        let judged = crossing.checks(|all| {
            let reading = json!({"bytes": ledger.len(), "sha256": sha256_of(&ledger)});
            let last = json!(at - 1);
            for member in ["pending", "ledger"] {
                all.boundary[member] = reading.clone();
            }
            all.pending["ledger"] = reading;
            all.boundary["last_seq"] = last.clone();
            all.boundary["last_acknowledged"]["seq"] = last;
            all.boundary["last_acknowledged"]["key"] = rows[at - 1].key.into();
            let gone = rows.iter().filter(|act| act.op == Op::Invalidate);
            all.boundary["invalidated"] = gone.map(|act| json!([act.key, act.version])).collect();
            for key in 0..keys {
                let version = held(key).filter(|act| act.op == Op::Fill && key != lacks.key);
                let hit = |act: Act| Replied::Hit {
                    version: 0,
                    bytes: pattern.content(key, act.version),
                    at_us: None,
                    judged_error: false,
                };
                all.answers[key as usize].replied = version.map_or(Replied::Miss, hit);
            }
            all.ledger = ledger;
            all.seed = seed;
        });
        let expected = if rests { "check:missed-fill" } else { "pass" };
        assert_eq!(told(&judged), expected, "{at}: {}", judged.2);
        let inherited = &judged.1.unwrap()["inherited"];
        assert_eq!(inherited["excused"], json!([lacks.key]), "{at}");
        assert_eq!(inherited["missed"], json!([]), "{at}");
        told_of[usize::from(rests)].push(at);
    }
    assert!(told_of.iter().all(|cuts| !cuts.is_empty()), "{told_of:?}");
}

/// The whole step passes in both forms, and the record states each member as the former's own files give it. The word of
/// the stream is told and judges nothing: a write that the preempt aborted, four writes with no other end than one that
/// the device refused or never gave, and a stream of conflicts alone each pass, the last as `not-shown`. A stream that
/// states no end, and one whose every write landed, are no result: nothing there shows that the preempt met it. A check
/// that took any conflict for a write on its way would call the last pass `outstanding`.
#[test]
fn a_takeover_passes_by_its_fence_and_its_boundary_and_tells_what_the_preempt_met() {
    for (form, plant, word) in [
        (Form::Foreign, Plant::Aborts, "aborted"),
        (Form::Refused, Plant::Nothing, "not-shown"),
    ] {
        let crossing = Crossing::new(form, plant);
        let (former, dir) = (crossing.former(), crossing.former().dir());
        let ledger = std::fs::read(dir.join(LEDGER)).unwrap();
        let reading = json!({"bytes": ledger.len(), "sha256": sha256_of(&ledger)});
        let (_, acts) = crossing.acts();
        let gone = acts.iter().filter(|act| act.op == Op::Invalidate);
        let gone: Vec<_> = gone.map(|act| json!([act.key, act.version])).collect();
        let open = standing(dir, "open", 1).unwrap();
        let started = state::read(dir, "cell-start.1").unwrap().unwrap();
        let mut record = crossing.boundary().unwrap();
        let times = ["last_acknowledged", "former_end"].map(|member| {
            let stated = record[member].as_object_mut().unwrap();
            stated.remove("at").unwrap()
        });
        assert!(times.iter().all(|at| at.as_str().unwrap().len() == 20));
        let taken = successor_record(&crossing.second().setup, 1).1.session;
        let last = acts.len() as u64 - 1;
        let expected = json!({
            "run": former.base().run, "cycle": former.base().cycle, "form": form.word(),
            "former": {
                "cell": instance_of(&crossing.step, "former"), "session": open["session"],
                "ordinal": 1, "started": sha256_of(started.as_bytes()),
            },
            "successor": {"cell": instance_of(&crossing.step, "successor"), "session": taken},
            "last_seq": last,
            "last_acknowledged": {"seq": last, "key": acts[last as usize].key},
            "invalidated": gone, "pending": reading, "ledger": reading, "listened": false,
            "replies": [], "silent": "ended", "former_end": {"cause": DEPOSED},
            "excluded_by": "preempt", "store": "carried",
            "limits": [
                "store-carried", "one-store-writer", "no-invalidation-asked", "no-write-ruled-out",
                "ended-former-unasked", "mark-made", "no-detach", "no-common-clock",
            ],
        });
        assert_eq!(record, expected, "{form:?}");

        let passed = crossing.checks(|_| {});
        assert_eq!(told(&passed), "pass", "{form:?}: {}", passed.2);
        let result = passed.1.unwrap();
        let owed = (0..former.exercise.keys)
            .filter(|key| crossing.acts().0.fate(*key) != Fate::Invalidated);
        let owed = owed.count();
        assert_eq!(
            (&result["open"], &result["at_preempt"], &result["inherited"]),
            (
                &json!("warm"),
                &json!(word),
                &json!({"owed": owed, "hit": owed, "missed": [], "excused": []})
            ),
            "{form:?}"
        );
        let judged = &result["former"];
        assert_eq!(
            (&judged["judged"], &judged["cause"]),
            (&json!("ended"), &json!(DEPOSED))
        );
        let takeover = &passed.2["takeover"];
        assert_eq!(takeover["boundary"], crossing.boundary().unwrap());
        assert_eq!(takeover["at_preempt"], json!(word));
        let stream = standing(dir, "pending", 1).unwrap();
        assert_eq!(takeover["former_pending"], stream);

        let ends = |submitted: u64, terminals: Value, outstanding: u64| {
            let ended =
                json!({"submitted": submitted, "terminals": terminals, "outstanding": outstanding});
            crossing.checks(|carried| carried.pending["ended"] = ended)
        };
        let of = |raw: u16, count: u64| json!({"status": {"nvme": raw << 1}, "count": count});
        let (landed, conflict, aborted) = (0, 0x83, 0x1b);
        for (word, submitted, terminals, outstanding) in [
            ("outstanding", 4, json!([]), 4),
            ("outstanding", 7, json!([of(landed, 3), of(conflict, 4)]), 0),
            (
                "outstanding",
                7,
                json!([of(landed, 2), of(0x80, 1), of(conflict, 3)]),
                1,
            ),
            ("not-shown", 8, json!([of(landed, 4), of(conflict, 4)]), 0),
            ("not-shown", 8, json!([of(landed, 4), of(conflict, 3)]), 1),
            (
                "not-shown",
                8,
                json!([of(landed, 3), of(0x80, 1), of(conflict, 4)]),
                0,
            ),
            (
                "aborted",
                9,
                json!([of(landed, 5), of(aborted, 1), of(conflict, 3)]),
                0,
            ),
        ] {
            let judged = ends(submitted, terminals.clone(), outstanding);
            assert_eq!(told(&judged), "pass", "{terminals}");
            assert_eq!(judged.1.unwrap()["at_preempt"], json!(word), "{terminals}");
        }
        let unmet = "no preempt met it";
        withheld(&ends(9, json!([of(landed, 9)]), 0), unmet);
        withheld(&ends(9, json!([of(landed, 5), of(0x80, 4)]), 0), unmet);
        let running = crossing.checks(|carried| carried.pending["ended"] = Value::Null);
        withheld(&running, "states no end of its stream");
        let apart = crossing.checks(|carried| carried.pending["together"] = false.into());
        withheld(&apart, unmet);
    }
}
