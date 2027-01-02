//! Cases of the boundary of a takeover on a made mark, and of the check that reads it, over the two simulated rigs of
//! [`hosts_tests`](super::hosts_tests).
//!
//! The simulated device belongs to one thread, so the second host's whole tenure runs inside one turn of the former's
//! owner, and the former's records are whole only behind it. So the check here runs behind both tenures. It reads the
//! answers that the second host's owner gave to one read of each key while it served, through a connection that gives
//! them again.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::super::super::cell::boundary::{self, INSTANCE, Silent};
use super::super::super::cell::channel::{Call, Replied, Reply};
use super::super::super::cell::commands::{PATTERN, Seen, own_euid, patterned};
use super::super::super::cell::exercise::{Exercise, caused_end_record, record_name};
use super::super::super::cell::inputs::{Base, Launch};
use super::super::super::cell::ledger::{Book, LEDGER, Ledger, Line};
use super::super::super::cell::measure::clock_us;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::pattern::{Act, Fate, Pattern};
use super::super::super::cell::rules::{Arm, Event, Opening};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::super::io2::tenure_tests::lifecycle_once_free;
use super::super::boundary::{
    ASKED, DETACHED, FORMER, LISTED, Listening, SESSION, SUCCESSOR, mark, probing,
};
use super::super::commands::cause;
use super::super::commands_tests::remote;
use super::super::crash::{STOOD, Timing, checking, filled, filling};
use super::super::crash_tests::{Cycle, tagged};
use super::super::instants::{Given, line};
use super::super::owner_tests::shape;
use super::super::successor;
use super::super::successor_tests::successor_record;
use super::checks_tests::untried;
use super::disk_tests::OWN;
use super::fence::Fence;
use super::fence_tests::{Run, standing, unequal, without};
use super::form::Form;
use super::hosts_tests::{Plant, Step, opened_cold, stepped};
use super::pairing::Pairing;
use super::records::Pending;
use super::verdict::{Taken, Taking};
use crate::bind::record_step::{RecordStep, scripted_run};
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

/// The carried records of one check and the second host's answers, which a case changes ahead of it. A null `pending` is a
/// record that the caller did not carry. `filled` keeps the ledger that the second host's own fill left.
struct Carried {
    boundary: Value,
    pending: Value,
    open: Value,
    ledger: Vec<u8>,
    answers: Vec<Reply>,
    arm: Arm,
    event: Event,
    seed: u64,
    filled: bool,
    apart: bool,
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
        let cold = i32::from(plant == Plant::OpensCold);
        assert_eq!(exits, [0, cold, 0, 0], "{:?}", step.lines);
        assert_eq!(step.unchanged(), Ok(()), "the caller's own comparison");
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
        let form = form.map(|form| ("TAKEOVER", form.word()));
        let words: HashMap<String, OsString> = (given.iter().chain(&form).chain(more))
            .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value.into()))
            .collect();
        let var = |name: &str| words.get(name).cloned();
        let of = (own_euid(), (issued(), shape().bytes));
        let exercise = &self.former().exercise;
        let mut out = Vec::new();
        let exit = mark(&var, exercise, of, (listening, timing), &mut out);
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
        let listens = replies.is_some();
        let owner = |session| Ok(Owner(session, replies.unwrap().to_vec()));
        self.probes_by(form, (&|_: &Path| Ok(listens), owner))
    }

    /// `probes_by` runs `probe` under the word `form` with a connection that `owner` makes for the former's session.
    fn probes_by<C: Call>(
        &self,
        form: Option<Form>,
        (listening, owner): (Listening<'_>, impl FnOnce(u64) -> Result<C, String>),
    ) -> Run {
        INSTANCE.set(Some(instance_of(&self.step, "former")));
        let (_, record) = successor_record(&self.second().setup, 1);
        let session = record.session.unwrap().to_string();
        let var = |name: &str| match name.strip_prefix("KESTRIKE_CELL_")? {
            SESSION => Some(session.as_str().into()),
            "TAKEOVER" => Some(form?.word().into()),
            _ => None,
        };
        let connect =
            |_: &Exercise, _: &Pattern, opening: &Opening| owner(opening.session.unwrap());
        let mut out = Vec::new();
        let exercise = &self.former().exercise;
        let exit = probing(&var, exercise, own_euid(), (listening, connect), &mut out);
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

/// An owner of the former's session that acknowledges its first ask and ends ahead of the second. `stood` gets the record
/// that stands on the former's host at the first.
struct Falls<'a> {
    session: u64,
    crossing: &'a Crossing,
    stood: &'a RefCell<Option<Value>>,
}

impl Call for Falls<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        if request.op == Op::Get {
            return Err("the channel ended".to_owned());
        }
        self.stood.replace(self.crossing.boundary());
        Ok(Reply {
            session: self.session,
            replied: Replied::Acked,
        })
    }
}

/// An owner of the second host's session that acknowledges each act.
struct Acknowledges(u64);

impl Call for Acknowledges {
    fn call(&mut self, _: Request) -> Result<Reply, String> {
        Ok(Reply {
            session: self.0,
            replied: Replied::Acked,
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
            arm: Arm::Event,
            event: Event::Successor,
            seed: self.second().exercise.seed,
            filled: false,
            apart: false,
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

    /// `lays` writes the copies of `carried` and returns the exercise of a command on the second host that is given them.
    fn lays(&self, carried: &Carried) -> Exercise {
        INSTANCE.set(Some(instance_of(&self.step, "successor")));
        let laid = |name: &str, bytes: &[u8]| {
            let path = self.copies.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let stream = laid("cell-pending.1", b"");
        let mut boundary = carried.boundary.clone();
        if carried.pending.is_null() {
            std::fs::remove_file(stream).unwrap();
        } else {
            // A text that is no pending record is laid as it stands.
            let text = match carried.pending.as_str() {
                Some(text) => text.to_owned(),
                None => line(&serde_json::from_value::<Pending>(carried.pending.clone()).unwrap()),
            };
            // `mark` read the record that the caller carries, but where a case parts the two.
            if !carried.apart {
                boundary["former"]["stream"] = sha256_of(text.as_bytes()).into();
            }
            std::fs::write(stream, text).unwrap();
        }
        let record = |record: &Value| format!("{record}\n");
        let peer = (
            laid("open", record(&carried.open).as_bytes()),
            laid(LEDGER, &carried.ledger),
        );
        let boundary = laid("boundary", record(&boundary).as_bytes());
        // The command takes the three copies with the event `successor` alone.
        let paired = carried.event == Event::Successor;
        Exercise {
            event: carried.event,
            arm: carried.arm,
            peer: paired.then_some(peer),
            boundary: paired.then_some(boundary),
            seed: carried.seed,
            ..self.second().exercise.clone()
        }
    }

    fn checked(&self, carried: Carried) -> Judged {
        let exercise = self.lays(&carried);
        let taking = Taking {
            form: self.form,
            bound: shape().bytes,
            own: issued(),
        };
        // A check leaves its report and an empty ledger under the seed that it was given.
        let dir = self.second().dir();
        let ledger = (!carried.filled).then_some(LEDGER);
        for name in ledger.into_iter().chain([record_name("check", 1).as_str()]) {
            let _ = std::fs::remove_file(dir.join(name));
        }
        let seen = Seen {
            boot: None,
            host_time: false,
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| Ok(Again(&carried.answers));
        let seams = (|_: &Path| Ok(true), connect);
        let (pattern, _) = exercise.loaded().unwrap();
        let mut out = Vec::new();
        let by = (own_euid(), Some(taking));
        let exit = checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
        let out = String::from_utf8(out).unwrap();
        let result = tagged(&out, "RESULT");
        assert_eq!(result.is_some(), exit == 0, "{out}");
        let printed = out.lines().filter(|line| !line.is_empty()).map(|line| {
            let (tag, text) = line.split_once(' ').unwrap();
            (tag, serde_json::from_str::<Value>(text).unwrap())
        });
        let printed: Vec<_> = printed.collect();
        let (verdict, behind) = printed.split_at(printed.len().min(2));
        let tags: Vec<_> = verdict.iter().map(|(tag, _)| *tag).collect();
        let (tagged, listed) = match exit == 0 {
            true => (vec!["RESULT", "CLOCK"], carried.event == Event::Successor),
            false => (Vec::new(), false),
        };
        assert_eq!(tags, tagged, "{out}");
        let gone = listed.then(|| gone(&carried, &pattern));
        assert_eq!(behind, gone.unwrap_or_default(), "{out}");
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

    /// The former's whole pattern under `seed`, for a ledger of its first acts.
    fn seeded(&self, seed: u64) -> Rows {
        let exercise = Exercise {
            seed,
            ..self.former().exercise.clone()
        };
        let (pattern, _) = exercise.loaded().unwrap();
        Rows {
            seed,
            header: serde_json::to_string(&exercise.header()).unwrap(),
            acts: pattern.acts(),
            pattern,
            session: self.rows().lines[0].session,
        }
    }
}

/// The acts of a former's pattern, of which a case lays the first ones as its ledger.
struct Rows {
    seed: u64,
    header: String,
    pattern: Pattern,
    acts: Vec<Act>,
    session: u64,
}

impl Rows {
    /// `ledger` is the former's ledger behind the first `count` acts.
    fn ledger(&self, count: usize) -> Vec<u8> {
        let row = |(seq, act): (u64, &Act)| {
            let line = Line {
                seq,
                op: act.op,
                key: act.key,
                version: act.version,
                session: self.session,
            };
            serde_json::to_string(&line).unwrap() + "\n"
        };
        let rows: String = (0..).zip(&self.acts[..count]).map(row).collect();
        format!("{}\n{rows}", self.header).into_bytes()
    }

    /// The act that `key` holds behind the first `count` ones, where that is a fill.
    fn filled(&self, count: usize, key: u64) -> Option<Act> {
        let last = self.acts[..count].iter().rfind(|act| act.key == key);
        last.filter(|act| act.op == Op::Fill).copied()
    }

    /// `lays` puts a former into `all` whose ledger holds the first `whole` acts and whose stream was answered behind the
    /// first `inside`. The second host answers each key as those inside leave it, but for the `missed` ones.
    fn lays(&self, all: &mut Carried, (inside, whole): (usize, usize), missed: &[u64]) {
        let reading = |count: usize| {
            let bytes = self.ledger(count);
            json!({"bytes": bytes.len(), "sha256": sha256_of(&bytes)})
        };
        let (opening, last) = (reading(inside), self.acts[inside - 1]);
        all.boundary["pending"] = opening.clone();
        all.boundary["ledger"] = reading(whole);
        all.pending["ledger"] = opening;
        all.boundary["last_seq"] = json!(inside - 1);
        all.boundary["last_acknowledged"]["seq"] = json!(inside - 1);
        all.boundary["last_acknowledged"]["key"] = last.key.into();
        let gone = (self.acts[..inside].iter()).filter(|act| act.op == Op::Invalidate);
        all.boundary["invalidated"] = gone.map(|act| json!([act.key, act.version])).collect();
        self.answers(all, inside, missed);
        (all.ledger, all.seed) = (self.ledger(whole), self.seed);
    }

    /// `answers` has the second host answer each key as the first `inside` acts leave it, but for the `missed` ones.
    fn answers(&self, all: &mut Carried, inside: usize, missed: &[u64]) {
        for (key, answer) in (0..).zip(&mut all.answers) {
            let act = self.filled(inside, key);
            let hit = |act: Act| Replied::Hit {
                version: 0,
                bytes: self.pattern.content(key, act.version),
                at_us: None,
                judged_error: false,
            };
            let act = act.filter(|_| !missed.contains(&key));
            answer.replied = act.map_or(Replied::Miss, hit);
        }
    }
}

/// What a judged check prints behind its `CLOCK`, in the order of the carried boundary's list: a line for each invalidation
/// there with its key, its version and what the second host answered for the key. A hit is `later` where its bytes are the
/// pattern's at a later version.
fn gone(carried: &Carried, pattern: &Pattern) -> Vec<(&'static str, Value)> {
    let listed = carried.boundary["invalidated"].as_array().unwrap();
    let of = |row: &Value| {
        let (key, version) = (row[0].as_u64().unwrap(), row[1].as_u64().unwrap());
        let answer = match &carried.answers[key as usize].replied {
            Replied::Hit { bytes, .. } => {
                let later = (version + 1..version + 4).any(|v| pattern.content(key, v) == *bytes);
                if later { "later" } else { "stale" }
            }
            _ => "miss",
        };
        let line = json!({"key": key, "version": version, "answer": answer});
        ("INVALIDATED", line)
    };
    listed.iter().map(of).collect()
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

/// `mark` decides each of its rules ahead of the record. A stream that ended with every write landed met no preempt, one
/// that still runs has met none yet, a record with no one reading of the ledger bounds nothing, and in the form `refused`
/// a late record that is missing, is no late attempt or holds a command that the device took gives no boundary; the last
/// stays the finding of `late`. A ledger that lost a row of the reading gives none either. So does another word than the
/// start's, a word of a detach, and no word over an armed start, whose mark would name a detach. Each leaves the state
/// directory's names as they stood, and no lock: a later `mark` over the whole records gives one behind all of them. A
/// second `mark` and a second `probe` are refused, and so is a `probe` under another word.
#[test]
fn mark_refuses_each_record_of_the_former_that_bounds_no_takeover_and_leaves_no_entry() {
    let crossing = Crossing::unmarked(Form::Refused, Plant::Aborts);
    let dir = crossing.former().dir();
    let names = || {
        let entries = std::fs::read_dir(dir).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name())
            .collect::<BTreeSet<_>>()
    };
    let stood = names();
    let refused = |exit: i32, ran: Run, what: &str| {
        assert_eq!(ran, (exit, String::new()), "{what}");
        assert_eq!(names(), stood, "{what}");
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
    let rows: [(&str, Change); 9] = [
        ("a further stream of the tenure", |record| {
            record["first"] = 13.into();
        }),
        ("every write landed", landed),
        ("the stream still runs, as ahead of the preempt", |record| {
            record["ended"] = Value::Null;
        }),
        ("no whole listing of the store", |record| {
            record["store_files"] = Value::Null;
        }),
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
    let rows = std::fs::read(dir.join(LEDGER)).unwrap();
    let header = rows.split_inclusive(|byte| *byte == b'\n').next().unwrap();
    let unfilled = |text: &str| {
        pending(text, &|record| {
            record["ledger"] = json!({"bytes": header.len(), "sha256": sha256_of(header)});
        })
    };
    let ran = without(dir, ("pending", 1), &unfilled, || crossing.marks());
    refused(1, ran, "no fill ahead of the answer");
    let ran = without(dir, ("end", 1), &|_| Some("{}\n".to_owned()), || {
        crossing.marks()
    });
    refused(1, ran, "an entry that is no end record");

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
    let further = |text: &str| {
        pending(text, &|record| {
            record["ask"] = (record["ask"].as_u64().unwrap() + 1).into();
        })
    };
    let early = without(dir, ("pending", 1), &further, || crossing.marks());
    refused(
        1,
        early,
        "a late record of an earlier ask than the stream's",
    );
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

    let filling = Book::open(dir, &crossing.former().exercise.header()).unwrap();
    refused(2, crossing.marks(), "a fill that holds the ledger");
    drop(filling);
    let held = lifecycle_once_free(dir).unwrap();
    refused(
        2,
        crossing.marks(),
        "a command that holds the lifecycle lock",
    );
    drop(held);
    let [own, other] = ["former", "successor"].map(|role| instance_of(&crossing.step, role));
    for (words, what) in [
        (&[(FORMER, other.as_str())][..], "one cell twice"),
        (&[(SUCCESSOR, own.as_str())], "this host twice"),
        (
            &[(FORMER, other.as_str()), (SUCCESSOR, own.as_str())],
            "the two cells swapped",
        ),
        (
            &[(SUCCESSOR, "host-b")],
            "a successor that is no instance ID",
        ),
    ] {
        refused(2, crossing.marks_as(Some(crossing.form), words), what);
    }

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
/// of the wait would state an owner that listens still, and the record's silence would then decide nothing. Where no
/// end comes, `mark` states none at the limit; `probe` states the one that stands by then, and the check gives no result,
/// since that owner ended behind the look.
#[test]
fn mark_waits_for_the_former_s_end_ahead_of_its_look_and_states_none_at_its_limit() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let (end, cause) = (dir.join(record_name("end", 1)), crossing.cause());
    let limit_us = crossing.former().base().limit_s * 1_000_000;
    let waits = |comes: bool| {
        std::fs::remove_file(&end).unwrap();
        // The rules on the start decide ahead of the wait: with no end on file this call would else pause.
        let other = crossing.marks_as(Some(Form::Refused), &[]);
        assert_eq!(other, (2, String::new()), "another form than the start's");
        let (now, pauses) = (Cell::new(1_000_u64), Cell::new(0));
        let mut clock = || Some(now.get());
        let mut pause = |_| {
            pauses.set(pauses.get() + 1);
            // Another command of the former can take the lifecycle lock while `mark` waits.
            drop(lifecycle_once_free(crossing.former().dir()).unwrap());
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
    // The disk states the stream's end once more behind its last terminal, and the boundary names that record by its
    // digest. So `mark` takes a write with no terminal only where the start's end is on record.
    let open = |text: &str| {
        let mut record: Pending = serde_json::from_str(text).unwrap();
        let ended = record.ended.as_mut().unwrap();
        ended.terminals[0].count -= 1;
        ended.outstanding = 1;
        Some(line(&record))
    };
    std::fs::remove_file(&end).unwrap();
    let early = without(dir, ("pending", 1), &open, || {
        let mut now = 1_000;
        let mut clock = || {
            now += limit_us / 2;
            Some(now)
        };
        let mut pause = |_| ();
        let timing: Timing<'_> = (&mut clock, &mut pause);
        crossing.marks_by((Some(crossing.form), &[]), (&|_: &Path| Ok(true), timing))
    });
    assert_eq!(early, (1, String::new()), "a write with no terminal");
    assert_eq!(crossing.boundary(), None);
    crossing.ends(&cause);
    let ended = without(dir, ("pending", 1), &open, || crossing.marks());
    assert_eq!(ended.0, 0, "beside the start's end");
    std::fs::remove_file(dir.join(record_name("boundary", 1))).unwrap();
    // The disk of a former of the form `foreign` tries nothing late, so an entry there contradicts the form.
    state::publish(dir, "cell-late.1", b"{}\n").unwrap();
    assert_eq!(crossing.marks(), (1, String::new()), "a late record");
    std::fs::remove_file(dir.join("cell-late.1")).unwrap();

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
    withheld(&silent, "an owner that still listened when mark looked");
}

/// A start that began while `mark` waited is another former than the one whose end it waited for, also where a wipe had it
/// repeat the number and the session. `mark` exits 2 and
/// leaves no record: one of the earlier start's stream under the later start's session would name no start at all.
#[test]
fn mark_takes_no_start_that_began_behind_its_wait() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let (end, cause) = (dir.join(record_name("end", 1)), crossing.cause());
    let own = state::read(dir, "cell-start.1").unwrap().unwrap();
    let naming = ["cell-takeover.1", "cell-pending.1"];
    let mut clock = || Some(1_000_u64);
    // The launch behind a wipe leaves another start record under the number, and its form and its stream name that one.
    let relaunched = |record: &str| {
        let later = record.replace("\"monotonic_us\":", "\"monotonic_us\":7");
        assert_ne!(later, record);
        let (from, to) = (sha256_of(record.as_bytes()), sha256_of(later.as_bytes()));
        state::publish(dir, "cell-start.1", later.as_bytes()).unwrap();
        for name in naming {
            let text = state::read(dir, name).unwrap().unwrap();
            assert!(text.contains(&from), "{name}");
            state::publish(dir, name, text.replace(&from, &to).as_bytes()).unwrap();
        }
    };
    let stood = naming.map(|name| (name, state::read(dir, name).unwrap().unwrap()));
    std::fs::remove_file(&end).unwrap();
    let mut pause = |_| {
        crossing.ends(&cause);
        relaunched(&own);
    };
    let looks = |_: &Path| Ok(false);
    let seen = (&looks as Listening<'_>, (&mut clock as _, &mut pause as _));
    let (exit, out) = crossing.marks_by((Some(crossing.form), &[]), seen);
    assert_eq!((exit, out), (2, String::new()), "the same number");
    assert_eq!(standing(dir, "boundary", 1), None);
    for (name, text) in stood.iter().chain([&("cell-start.1", own.clone())]) {
        state::publish(dir, name, text.as_bytes()).unwrap();
    }

    std::fs::remove_file(&end).unwrap();
    let mut pause = |_| {
        crossing.ends(&cause);
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            let Some(kind) = name
                .strip_prefix("cell-")
                .and_then(|name| name.strip_suffix(".1"))
            else {
                continue;
            };
            let text = state::read(dir, &name).unwrap().unwrap();
            let second = |text: &str| text.replace("\"ordinal\":1", "\"ordinal\":2");
            let (from, to) = (
                sha256_of(own.as_bytes()),
                sha256_of(second(&own).as_bytes()),
            );
            let later = second(&text).replace(&from, &to);
            state::publish(dir, &record_name(kind, 2), later.as_bytes()).unwrap();
        }
    };
    let seen = (&|_: &Path| Ok(false), (&mut clock as _, &mut pause as _));
    let (exit, out) = crossing.marks_by((Some(crossing.form), &[]), (seen.0, seen.1));
    assert_eq!((exit, out), (2, String::new()));
    for start in [1, 2] {
        assert_eq!(standing(dir, "boundary", start), None, "{start}");
    }
}

/// A row behind the reading that `pending` stated counts as behind the boundary, also where it stands ahead of `mark`,
/// and `probe` closes the ledger with it: a copy taken ahead of `probe` does not fit the record. The row fails the cycle
/// as `check:6` also where the second host left no readback: that reason withholds a pass and hides no acknowledgment of
/// the former.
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

/// Rule 1 credits each fill of the former's ledger, one behind the boundary among them. The former invalidated a key inside
/// the boundary and filled it again behind it. An intact hit at the new version passes that rule, and the late row is told:
/// `check:6` behind the fence, and no result behind none. A hit at the version that the former invalidated is wrong by
/// rule 1, beside the fence and without it.
#[test]
fn a_hit_of_a_key_that_the_former_refilled_behind_the_boundary_is_judged_by_its_version() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let rows = crossing.seeded(crossing.former().exercise.seed);
    let refill = |act: &Act| act.op == Op::Fill && act.version > 1;
    let behind = rows.acts.iter().rposition(refill).expect("a refill");
    let Act { key, version, .. } = rows.acts[behind];
    let hits = |held: u64| {
        crossing.checks(|all| {
            rows.lays(all, (behind, behind + 1), &[]);
            all.answers[key as usize].replied = Replied::Hit {
                version: 0,
                bytes: rows.pattern.content(key, held),
                at_us: None,
                judged_error: false,
            };
        })
    };
    assert_eq!(told(&hits(version)), "check:6");
    assert_eq!(told(&hits(version - 1)), "check:1");
    without(crossing.second().dir(), ("fence", 1), &|_| None, || {
        withheld(&hits(version), "cell-fence.1 does not stand");
        assert_eq!(told(&hits(version - 1)), "check:1");
    });
}

/// `mark` lists the invalidations inside the reading of `pending` and none behind it. A record that listed a later one
/// would name one that the ledger does not hold inside the boundary, and the check would exit 2 over it in the place of the
/// finding. The late invalidation took a filled key from the second host, whose miss alone would read as a lost fill: the
/// check tells the acknowledgment.
#[test]
fn an_invalidation_behind_the_pending_answer_is_in_no_list_and_is_told_ahead_of_its_miss() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let lines = crossing.rows().lines;
    let behind = lines.iter().rposition(|line| line.op == Op::Invalidate);
    let behind = behind.expect("an invalidation");
    let ledger = std::fs::read(dir.join(LEDGER)).unwrap();
    let rows = ledger.split_inclusive(|byte| *byte == b'\n');
    let read = rows.take(1 + behind).collect::<Vec<_>>().concat();
    let shorter = |text: &str| {
        let changed = changing(text, |record| {
            record["ledger"] = json!({"bytes": read.len(), "sha256": sha256_of(&read)});
        })?;
        let record: Pending = serde_json::from_str(&changed).unwrap();
        Some(line(&record))
    };
    without(dir, ("pending", 1), &shorter, || {
        assert_eq!((crossing.marks().0, crossing.probes().0), (0, 0));
        let record = crossing.boundary().unwrap();
        let inside = lines[..behind].iter();
        let gone = inside.filter(|line| line.op == Op::Invalidate);
        let gone: Value = gone.map(|line| json!([line.key, line.version])).collect();
        let stated = (&record["last_seq"], &record["invalidated"]);
        assert_eq!(stated, (&json!(behind - 1), &gone));
        let rows = crossing.seeded(crossing.former().exercise.seed);
        for missed in [vec![], vec![lines[behind].key]] {
            let judged = crossing.checks(|all| rows.answers(all, behind, &missed));
            assert_eq!(told(&judged), "check:6", "{missed:?}");
        }
    });
}

/// The former is judged by what it said behind the boundary. An acknowledged fill, a hit or a mismatched get is
/// `check:6`, two other replies pass, and fewer than two with no word of silence are no record. A silent former passes
/// where it had ended, nobody listened at `mark` and its end's cause is one that the loss of its registration gives, alone
/// or with one word of the driver's kind: the request to retire the volume with its own tenure in it, or the withdrawal
/// beside a refused write of its stream, which a withdrawn store client would lack. A former whose end is on no record or
/// states a stop, as a clean end with no cause does, decides nothing: a stop ends any tenure, and an owner that still runs
/// can still answer. Every other cause is
/// `check:6-silent`: that of another tenure, the word for a later tenure in the former's own store and the loss of its
/// device among them.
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
        Value::from("Exit::Deposed"),
        word.replace("attempts: 1", "attempts: 2").into(),
        word.replace("Generation(1)", "Generation(2)").into(),
        word.replace("Host(1)", "Host(2)").into(),
        "Exit::Rerun(RecordedHolder)".into(),
        "Exit::Rerun(ControllerEvent): DeviceRequest".into(),
        format!("{word}: Reset: Reset").into(),
        format!("{word}: Other").into(),
        format!("clock, {word}").into(),
        format!("{word}Reset").into(),
    ] {
        assert_eq!(ended(cause.clone()), "check:6-silent", "{cause}");
    }
    let stopped = [
        Value::Null,
        format!("{word}; a stop was requested").into(),
        format!("{word}: Reset; a stop was requested").into(),
        "Exit::Rerun(Withdrawn); a stop was requested".into(),
    ];
    let undecided = "the former's silence decides nothing";
    for cause in stopped {
        let told = ended(cause.clone());
        assert!(
            told.starts_with("none: ") && told.ends_with(undecided),
            "{cause}: {told}"
        );
    }
    let withdrawn = "Exit::Rerun(Withdrawn)";
    // The stream holds a conflict, no refused write, or a write that failed with a status that deposes nobody. One with no
    // terminal can have been refused.
    let (conflict, landed, failed) = (0x83, 0, 0x80);
    let left = "none: the former ended withdrawn, and a write of its stream has no terminal: nothing shows a refused one";
    for (word, status, outstanding, expected) in [
        (withdrawn, conflict, 1, "pass"),
        ("Exit::Rerun(Withdrawn): Reset", conflict, 0, "pass"),
        (withdrawn, landed, 0, "check:6-silent"),
        (withdrawn, failed, 0, "check:6-silent"),
        (withdrawn, landed, 1, left),
        // Nothing on record orders the end of this stream against the preempt. The former's disk leaves a write with no
        // terminal where its wait at the hand-back ends as well, and the owner states this cause for each request to
        // retire its volume. The pass is the limit that `Pending::in_flight` states.
        (DEPOSED, landed, 1, "pass"),
    ] {
        let judged = crossing.checks(|carried| {
            carried.boundary["former_end"]["cause"] = word.into();
            let of = |raw: u16, count: u64| json!({"status": {"nvme": raw << 1}, "count": count});
            let terminals = match status {
                0 => json!([of(landed, 8)]),
                _ => json!([of(landed, 5), of(status, 3)]),
            };
            let submitted = 8 + outstanding;
            let ended =
                json!({"submitted": submitted, "terminals": terminals, "outstanding": outstanding});
            carried.pending["ended"] = ended;
        });
        assert_eq!(
            told(&judged),
            expected,
            "{word}, {status:#x}, {outstanding}"
        );
        let former = judged.1.map(|result| result["former"].is_null());
        assert_ne!(former, Some(expected == "pass"), "{word}, {status:#x}");
    }
    // An end that the loss of its registration gives and that did not come ahead of every ask decides nothing. Beside
    // another cause each stays a finding.
    type Change = fn(&mut Value);
    let silences: [(Change, &str); 3] = [
        (
            |record| record["listened"] = true.into(),
            "when mark looked",
        ),
        (
            |record| record["silent"] = Silent::Unanswered.word().into(),
            "left unanswered",
        ),
        (
            |record| record["replies"] = json!([["fill", "refused"]]),
            "left unanswered",
        ),
    ];
    for (row, (change, why)) in silences.into_iter().enumerate() {
        let judged = crossing.checks(|carried| change(&mut carried.boundary));
        withheld(&judged, why);
        let lost = crossing.checks(|carried| {
            change(&mut carried.boundary);
            carried.boundary["former_end"]["cause"] = "Exit::Deposed".into();
        });
        assert_eq!(told(&lost), "check:6-silent", "{row}");
        // Beside no end on record each is no result, and an acknowledgment, another start and a failed extent are told.
        let endless = |all: &mut Carried| {
            change(&mut all.boundary);
            all.boundary["former_end"] = Value::Null;
        };
        withheld(&crossing.checks(endless), undecided);
        let other = crossing.checks(|all| {
            endless(all);
            all.pending["started"] = digits("0").into();
        });
        assert_eq!(told(&other), "check:former", "{row}");
        let late = crossing.checks(|all| {
            endless(all);
            all.boundary["replies"] = json!([["fill", "acked"]]);
        });
        assert_eq!(told(&late), "check:6", "{row}");
    }
}

/// The cause of a withdrawn former counts by its stream, so a cycle that lacks the record of that stream's end is no
/// finding against it: the caller did not carry the record, carried it ahead of the end, or left another cycle's under its
/// name. Each is no result and names the record. An acknowledgment of the former stays a finding beside each.
#[test]
fn a_withdrawn_former_with_no_record_of_its_stream_s_end_is_no_result_and_no_finding() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    type Change = fn(&mut Value);
    let landed = |record: &mut Value| {
        let landed = json!([{"status": {"nvme": 0}, "count": 9}]);
        record["ended"] = json!({"submitted": 9, "terminals": landed, "outstanding": 0});
    };
    let rows: [(&str, Change); 4] = [
        ("does not read", |record| *record = Value::Null),
        ("states no end of its stream", |record| {
            record["ended"] = Value::Null;
        }),
        ("is of another run or cycle", |record| {
            record["cycle"] = 999.into();
        }),
        ("is of another run or cycle", |record| {
            record["run"] = "an-older-run".into();
        }),
    ];
    for (why, change) in rows {
        for cause in ["Exit::Rerun(Withdrawn)", DEPOSED] {
            let carries = |all: &mut Carried| {
                all.boundary["former_end"]["cause"] = cause.into();
                landed(&mut all.pending);
                change(&mut all.pending);
            };
            withheld(&crossing.checks(carries), why);
            let late = crossing.checks(|all| {
                carries(all);
                all.boundary["replies"] = json!([["fill", "acked"]]);
            });
            assert_eq!(told(&late), "check:6", "{why}: {cause}");
        }
    }
    let contradicts = crossing.checks(|all| {
        let refused = json!([{"status": {"nvme": 0x83 << 1}, "count": 4}]);
        all.pending["ended"] = json!({"submitted": 4, "terminals": refused, "outstanding": 1});
    });
    withheld(&contradicts, "is no pending record");
    for text in ["{\n", "{}\n", "[]"] {
        let malformed = crossing.checks(|all| {
            all.boundary["former_end"]["cause"] = "Exit::Rerun(Withdrawn)".into();
            all.pending = text.into();
        });
        withheld(&malformed, "is no pending record");
    }
    // Another stream of the same start, whose every write landed, is none that this withdrawal is judged by.
    let another = crossing.checks(|all| {
        all.boundary["former_end"]["cause"] = "Exit::Rerun(Withdrawn)".into();
        all.apart = true;
        landed(&mut all.pending);
    });
    withheld(&another, "is another one than mark read");
    // A stop ends any tenure, and the arm `control` asks the former for nothing.
    let withdrawn = |all: &mut Carried, behind: &str| {
        all.boundary["former_end"]["cause"] = format!("Exit::Rerun(Withdrawn){behind}").into();
        landed(&mut all.pending);
    };
    let plain = crossing.checks(|all| withdrawn(all, ""));
    assert_eq!(told(&plain), "check:6-silent");
    let stopped = crossing.checks(|all| withdrawn(all, "; a stop was requested"));
    withheld(&stopped, "behind a requested stop");
    let control = crossing.checks(|all| {
        withdrawn(all, "");
        all.arm = Arm::Control;
    });
    withheld(&control, "KESTRIKE_CELL_ARM is control");
}

/// The standing rule on the order of the two hosts' sessions stops at a silent former. Where that silence decides nothing,
/// a row of the former under its successor's session is told ahead of the withheld pass.
#[test]
fn a_row_under_the_successor_s_session_is_told_beside_a_silence_that_decides_nothing() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let endless = |all: &mut Carried| all.boundary["former_end"] = Value::Null;
    withheld(&crossing.checks(endless), "decides nothing");
    let session = &crossing.boundary().unwrap()["successor"]["session"];
    let rows = Rows {
        session: session.as_u64().unwrap(),
        ..crossing.seeded(crossing.former().exercise.seed)
    };
    let count = crossing.rows().lines.len();
    let disordered = crossing.checks(|all| {
        rows.lays(all, (count, count), &[]);
        endless(all);
    });
    assert_eq!(told(&disordered), "check:6");
}

/// The standing rule calls each silence that the landed form does not take `check:6-silent`. Where the pairing does not
/// read the records behind it, nothing shows which end it was: no result, with the read's reason. Another finding stays.
#[test]
fn a_silence_beside_records_that_the_pairing_does_not_read_is_no_finding() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let exercise = crossing.lays(&crossing.carried());
    let marked = boundary::read(&exercise).unwrap();
    std::fs::remove_file(&exercise.peer.as_ref().unwrap().1).unwrap();
    let pairing = Pairing::of(&exercise, 1, (crossing.form, crossing.form.taker()), marked);
    let mut report = json!({});
    pairing.stated(&mut report);
    assert_eq!(report["boundary"], crossing.boundary().unwrap());
    for (code, stays) in [
        ("check:6-silent", false),
        ("check:6", true),
        ("check:3", true),
    ] {
        let mut result = json!({"ok": false, "reason_code": code});
        pairing.judged(&mut result);
        assert_eq!(result["reason_code"] == code, stays, "{code}");
        let why = pairing.unmet(&result, std::iter::empty()).unwrap();
        assert!(why.contains("is unreadable"), "{why}");
    }
}

/// A start of the former that the records name otherwise stands in the place of a failure that rests on those records, as a
/// key that missed. It hides no failure of the second host's own under the same rule: one that opened cold missed no key
/// that the check owes.
#[test]
fn another_start_of_the_former_hides_no_failure_of_the_second_host_s_own() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let mut carried = crossing.carried();
    carried.pending["started"] = digits("0").into();
    let exercise = crossing.lays(&carried);
    let marked = boundary::read(&exercise).unwrap();
    let pairing = Pairing::of(&exercise, 1, (crossing.form, crossing.form.taker()), marked);
    for (missed, expected) in [(json!([]), "check:3"), (json!([0]), "check:former")] {
        let inherited = json!({"missed": missed, "excused": []});
        let mut result = json!({"ok": false, "reason_code": "check:3", "inherited": inherited});
        pairing.judged(&mut result);
        assert_eq!(result["reason_code"], expected);
    }
}

/// The former's launch parts two starts that draw one ordinal and one session, as a restore that left files of an earlier
/// launch behind can give them. `mark` takes no end record of another launch than the start's open record states, and that
/// record stays, since the owner puts its own end at no name that is held. A peer's open record of another launch than the
/// one `mark` read is `check:former`. The records of an owner and a `mark` that state no launch in the end and in the
/// boundary pass beside an open record that does.
#[test]
fn another_launch_of_the_former_is_another_start_by_its_end_and_by_its_open() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let (own, other) = ("a".repeat(32), "b".repeat(32));
    let ends = |launch: Option<&String>| {
        let base = Base {
            launch: launch.map(|id| Launch {
                id: id.clone(),
                state: (1, 1),
            }),
            ..crossing.former().base().clone()
        };
        let record = caused_end_record(&base, 1, &crossing.cause()).unwrap();
        state::publish(dir, &record_name("end", 1), record.as_bytes()).unwrap();
    };
    let opened = |text: &str| changing(text, |record| record["launch"] = own.clone().into());
    without(dir, ("open", 1), &opened, || {
        ends(Some(&other));
        for _ in 0..2 {
            assert_eq!(crossing.marks(), (1, String::new()), "another launch's end");
            assert_eq!(crossing.boundary(), None);
        }
        for launch in [Some(&own), None] {
            ends(launch);
            assert_eq!(crossing.marks().0, 0, "{launch:?}");
            assert_eq!(crossing.probes().0, 0, "{launch:?}");
            let stated = crossing.boundary().unwrap();
            assert_eq!(stated["former"]["launch"], json!(own), "{launch:?}");
            assert_eq!(told(&crossing.checks(|_| {})), "pass", "{launch:?}");
            let copied = crossing.checks(|all| all.open["launch"] = other.clone().into());
            assert_eq!(told(&copied), "check:former", "{launch:?}");
            let unstated = crossing.checks(|all| {
                let former = all.boundary["former"].as_object_mut().unwrap();
                assert!(former.remove("launch").is_some());
            });
            assert_eq!(told(&unstated), "pass", "{launch:?}");
            std::fs::remove_file(dir.join(record_name("boundary", 1))).unwrap();
        }
    });
}

/// The pending record holds the digest of its start's record beside the launch of the disk that wrote it. With the open
/// record and the caused end of another launch laid beside the former's start record and pending record, `mark` gives no
/// boundary: one that went on would join that start's digest with the other launch, and each later comparison would hold
/// one half alone. Beside an open record and an end of its own launch `mark` passes, and the check says that the launch
/// was compared; a carried pending record of another launch than the boundary's is `check:former` there. A pending record
/// that states no launch, as a disk of an earlier build wrote it, is held to none, and the check says so.
#[test]
fn a_pending_record_of_another_launch_than_the_open_record_bounds_no_takeover() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let (own, other) = ("a".repeat(32), "b".repeat(32));
    let ends = |launch: &String| {
        let base = Base {
            launch: Some(Launch {
                id: launch.clone(),
                state: (1, 1),
            }),
            ..crossing.former().base().clone()
        };
        let record = caused_end_record(&base, 1, &crossing.cause()).unwrap();
        state::publish(dir, &record_name("end", 1), record.as_bytes()).unwrap();
    };
    let opened = |launch: &String| {
        let launch = launch.clone();
        move |text: &str| changing(text, |record| record["launch"] = launch.clone().into())
    };
    let streamed = |text: &str| {
        let mut record: Pending = serde_json::from_str(text).unwrap();
        assert_eq!(
            record.launch, None,
            "premise: the rig's owner has no launch"
        );
        record.launch = Some(own.clone());
        Some(line(&record))
    };
    let launched = |judged: &Judged| {
        let result = judged.1.as_ref().expect("a result");
        assert_eq!(
            result["former_launch"],
            judged.2["takeover"]["former_launch"]
        );
        result["former_launch"].clone()
    };
    without(dir, ("pending", 1), &streamed, || {
        without(dir, ("open", 1), &opened(&other), || {
            ends(&other);
            for _ in 0..2 {
                let ran = crossing.marks();
                assert_eq!(ran, (1, String::new()), "another launch's open and end");
                assert_eq!(crossing.boundary(), None);
            }
        });
        without(dir, ("open", 1), &opened(&own), || {
            ends(&own);
            assert_eq!(crossing.marks().0, 0);
            assert_eq!(crossing.probes().0, 0);
            let passed = crossing.checks(|_| {});
            assert_eq!(told(&passed), "pass");
            assert_eq!(launched(&passed), json!("compared"));
            let copied = crossing.checks(|all| all.pending["launch"] = other.clone().into());
            assert_eq!(told(&copied), "check:former");
            let older = crossing.checks(|all| {
                assert!(
                    all.pending
                        .as_object_mut()
                        .unwrap()
                        .remove("launch")
                        .is_some()
                );
            });
            assert_eq!(told(&older), "pass");
            assert_eq!(launched(&older), json!("not-compared"));
            std::fs::remove_file(dir.join(record_name("boundary", 1))).unwrap();
        });
    });
    // The pending record as the rig's disk wrote it states no launch: `mark` holds the open record to none.
    without(dir, ("open", 1), &opened(&own), || {
        ends(&own);
        assert_eq!(crossing.marks().0, 0);
        assert_eq!(crossing.probes().0, 0);
        let passed = crossing.checks(|_| {});
        assert_eq!(told(&passed), "pass");
        assert_eq!(launched(&passed), json!("not-compared"));
    });
}

/// The bytes behind the ledger's last line feed are a row whose act the former may have acknowledged: here one more fill of
/// the last row's key, at the version above that key's last and under the number behind the last row's. `mark` and `probe`
/// give no result over them and leave them as they stood, so a second try meets them too; one that cut them would find a
/// clean ledger there, and the cycle would pass. A reader that refused only a row which repeats the one ahead of it would
/// take these. The appender's own open keeps its cut.
#[test]
fn a_row_of_the_former_with_no_line_feed_gives_no_boundary_and_no_probe_and_stays() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    let ledger = dir.join(LEDGER);
    let whole = std::fs::read(&ledger).unwrap();
    let rows = crossing.rows().lines;
    let last = rows.last().expect("a row of the former");
    let versions = rows.iter().filter(|row| row.key == last.key);
    let version = versions.map(|row| row.version).max().unwrap() + 1;
    let next = Line {
        seq: last.seq + 1,
        op: Op::Fill,
        version,
        ..*last
    };
    let torn = [&whole[..], serde_json::to_string(&next).unwrap().as_bytes()].concat();
    let fed = String::from_utf8([&torn[..], b"\n"].concat()).unwrap();
    let header = crossing.former().exercise.header();
    let fed = Ledger::parse(&fed, Some(&header)).map(|ledger| ledger.lines.len());
    assert_eq!(
        fed,
        Ok(rows.len() + 1),
        "premise: with its line feed the row is the ledger's next"
    );
    let twice = |command: &dyn Fn() -> Run, what: &str| {
        let stood = crossing.boundary();
        std::fs::write(&ledger, &torn).unwrap();
        for _ in 0..2 {
            assert_eq!(command(), (2, String::new()), "{what}");
            assert!(std::fs::read(&ledger).unwrap() == torn, "{what}");
            assert_eq!(crossing.boundary(), stood, "{what}");
        }
        std::fs::write(&ledger, &whole).unwrap();
        assert_eq!(command().0, 0, "{what} over the whole rows");
    };
    twice(&|| crossing.marks(), "mark");
    twice(&|| crossing.probes(), "probe");
    std::fs::write(&ledger, &torn).unwrap();
    assert!(Book::open(dir, &header).unwrap().is_some());
    assert!(
        std::fs::read(&ledger).unwrap() == whole,
        "the appender's cut"
    );
}

/// The standing verdict, the rules of the pair and the report rest on one reading of the boundary record. Here the record at
/// its path gains an acknowledged fill and names another start of the former between the standing check and those rules. A
/// check that read it again for them would tell `check:former`, and one that read it again for the report would state the
/// acknowledgment beside a pass.
#[test]
fn the_report_states_the_boundary_that_the_standing_verdict_was_read_from() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let (path, mut later) = (
        crossing.copies.join("boundary"),
        crossing.boundary().unwrap(),
    );
    later.as_object_mut().unwrap().remove("silent");
    later["replies"] = json!([["fill", "acked"], ["get", "miss"]]);
    later["former"]["ordinal"] = 2.into();
    let replaced = path.clone();
    STOOD.set(Some(Box::new(move || {
        std::fs::write(replaced, format!("{later}\n")).unwrap();
    })));
    let judged = crossing.checks(|_| {});
    let stands: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(stands["replies"][0], json!(["fill", "acked"]));
    assert_eq!(told(&judged), "pass");
    let stated = &judged.2["takeover"]["boundary"];
    assert_eq!(*stated, crossing.boundary().unwrap());
}

/// A second host that took the volume over and opened cold fails by the standing rule on the carried store, in the check that
/// its command runs. No fence record stands as its `successor` first asks. That line refuses the cold open and prints
/// nothing, behind the fence that the disk then publishes: one that refused ahead of its ask would leave the check no
/// fence and so no result. With the fence the rule's finding is told, with no fill named as lost. Where that host also
/// misses a filled key of the former that no rule excuses, the word is the missed fill's and the result names the key: a
/// judge that kept `check:3` there would name no lost fill.
#[test]
fn a_second_host_that_opened_cold_behind_its_takeover_fails_by_the_carried_store() {
    let crossing = Crossing::new(Form::Foreign, Plant::OpensCold);
    let dir = crossing.second().dir();
    assert_eq!(
        crossing.step.lines[1],
        (1, String::new()),
        "the line of successor"
    );
    let (pattern, _) = crossing.acts();
    let kept = |key: &u64| pattern.fate(*key) != Fate::Invalidated;
    let key = (0..crossing.former().exercise.keys).find(kept);
    let key = key.expect("a key whose last row is a fill");
    opened_cold(dir, || {
        assert_eq!(told(&crossing.checks(|_| {})), "check:3");
        let missed = crossing.checks(|all| all.answers[key as usize].replied = Replied::Miss);
        assert_eq!(told(&missed), "check:missed-fill");
        assert_eq!(missed.1.unwrap()["inherited"]["missed"], json!([key]));
        let fenceless = crossing.changed("fence", &|_| None);
        withheld(&fenceless, "cell-fence.1 does not stand");
    });
}

/// A former that acknowledges the fill of `probe` and then falls silent is late by that one reply, also where it ends
/// behind it with a cause that would pass. The record that stands while `probe` asks says that the owner left an ask
/// unanswered, so a `probe` that ends there leaves a cycle that does not pass.
#[test]
fn a_former_that_acknowledges_and_falls_silent_is_late_and_a_probe_cut_short_passes_nobody() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    assert_eq!(crossing.marks().0, 0);
    let stood = RefCell::new(None);
    let looks = Cell::new(0);
    let listening = |_: &Path| Ok(looks.replace(looks.get() + 1) == 0);
    let owner = |session| {
        Ok(Falls {
            session,
            crossing: &crossing,
            stood: &stood,
        })
    };
    let (exit, _) = crossing.probes_by(Some(crossing.form), (&listening, owner));
    assert_eq!(exit, 0);
    let record = crossing.boundary().unwrap();
    let stated = (&record["replies"], &record["silent"]);
    let left = (&json!([["fill", "acked"]]), &json!("unanswered"));
    assert_eq!(
        stated, left,
        "an owner that probe reached left its get unanswered"
    );
    assert_eq!(record["former_end"]["cause"], json!(DEPOSED));
    assert_eq!(told(&crossing.checks(|_| {})), "check:6");

    let stood = stood.take().expect("a record ahead of the first ask");
    let stated = (&stood["replies"], &stood["silent"], &stood["ledger"]);
    assert_eq!(
        stated,
        (&json!([]), &json!("unanswered"), &record["ledger"])
    );
    assert_eq!(stood["former_end"], record["former_end"]);
    let cut = crossing.checks(|all| all.boundary = stood);
    withheld(&cut, "an ask of probe that the former left unanswered");
}

/// One row behind the reading of `pending` is one acknowledgment behind the boundary, a fill and an invalidation alike,
/// and wherever in the former's pattern the reading ends.
#[test]
fn one_row_behind_the_pending_answer_is_late_whatever_it_acknowledged() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let rows = crossing.seeded(crossing.former().exercise.seed);
    let mut late = Vec::new();
    for inside in 1..rows.acts.len() {
        let judged = crossing.checks(|all| rows.lays(all, (inside, inside + 1), &[]));
        assert_eq!(told(&judged), "check:6", "{inside}");
        late.push(rows.acts[inside].op);
    }
    assert!(late.contains(&Op::Fill) && late.contains(&Op::Invalidate));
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
    let unnamed = |text: &str| changing(text, |record| record["former"]["instance"] = Value::Null);
    let unnamed = crossing.changed("successor", &unnamed);
    assert_eq!(
        told(&unnamed),
        "check:former",
        "a successor's record that names no host"
    );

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
    let inputs: [(&str, Change); 7] = [
        ("another key at last_seq", |all| {
            let key = all.boundary["last_acknowledged"]["key"].as_u64().unwrap();
            all.boundary["last_acknowledged"]["key"] = (key ^ 1).into();
        }),
        ("another list of invalidations", |all| {
            let gone = all.boundary["invalidated"].as_array_mut().unwrap();
            assert!(gone.pop().is_some());
        }),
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
    let unlisted = |all: &mut Carried| all.pending["store_files"] = Value::Null;
    withheld(&crossing.checks(unlisted), "no whole listing of the store");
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
    // The control of one host is a start that took nothing over. This one did, and its empty ledger would owe no fill.
    let control = crossing.checks(|all| (all.event, all.arm) = (Event::Plain, Arm::Control));
    withheld(&control, "KESTRIKE_CELL_EVENT is not successor");
    // Its fence names the former's key, so it is no such start with its successor record gone either.
    let mut carried = crossing.carried();
    (carried.event, carried.arm) = (Event::Plain, Arm::Control);
    let exercise = crossing.lays(&carried);
    let taking = Taking {
        form: crossing.form,
        bound: shape().bytes,
        own: issued(),
    };
    let verdict = without(crossing.second().dir(), ("successor", 1), &|_| None, || {
        let holds = json!({"ok": true, "reason_code": null});
        Taken::of(&exercise, 1, taking, None)
            .ruled(json!({}), Ok((holds, "{}".to_owned())))
            .1
    });
    let why = verdict.unwrap_err();
    assert!(
        why.contains("KESTRIKE_CELL_EVENT is not successor"),
        "{why}"
    );
}

/// The two hosts' records name the same four extents, or the second host read blocks that the former never wrote: no
/// result. The second host's checks are held as behind a restart: no verdict that holds without its readback record, and
/// an unequal extent fails one, also where the former's records would withhold a pass.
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
    let uncompared = |text: &str| Some(text.replacen("\"equal\":true", "\"equal\":false", 1));
    for kind in ["overwrite", "readback"] {
        withheld(
            &crossing.changed(kind, &uncompared),
            "a read that states no other byte",
        );
        let judged = crossing.changed(kind, &unequal);
        assert_eq!(told(&judged), format!("check:{kind}"));
        let running = without(crossing.second().dir(), (kind, 1), &unequal, || {
            crossing.checks(|all| all.pending["ended"] = Value::Null)
        });
        assert_eq!(told(&running), format!("check:{kind}"), "no end");
        let untried = crossing.changed(kind, &untried);
        withheld(
            &untried,
            "a command that was never tried and none that failed",
        );
    }
    let failed = |text: &str| {
        let mut record: super::records::Overwrite = serde_json::from_str(text).unwrap();
        let row = &mut record.extents[1];
        row.write = Some(super::records::Raw::Nvme(262));
        (row.read.read, row.read.equal) = (None, false);
        Some(line(&record))
    };
    let judged = crossing.changed("overwrite", &failed);
    assert_eq!(told(&judged), "check:overwrite", "a write that failed");
}

/// Each key whose last row inside the boundary is a fill answers a hit, or the cycle reads `check:missed-fill` and names
/// the key, also with no readback. The standing rules excuse the key of the first act that the former's ledger lacks,
/// since that act can have taken effect with no acknowledgment. The result names an excused key. Its miss shows neither a
/// lost fill nor a kept one, wherever the key stands, and the cycle is no result. Beside another miss that one is told.
#[test]
fn a_filled_key_of_the_former_that_misses_fails_the_cycle_and_an_excused_one_withholds() {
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
        let late = crossing.checks(|all| {
            misses(all, key);
            all.boundary.as_object_mut().unwrap().remove("silent");
            all.boundary["replies"] = json!([["fill", "acked"], ["get", "miss"]]);
        });
        assert_eq!(told(&late), "check:6", "{key}, beside a late reply");
        let control = crossing.checks(|all| {
            misses(all, key);
            all.arm = Arm::Control;
            all.boundary.as_object_mut().unwrap().remove("silent");
            all.boundary["replies"] = json!([["fill", "acked"], ["get", "miss"]]);
        });
        assert_eq!(told(&control), "check:missed-fill", "{key}, no rule 6");
        let other = crossing.checks(|all| {
            misses(all, key);
            all.pending["started"] = digits("0").into();
        });
        assert_eq!(told(&other), "check:former", "{key}, of another start");
        let uncarried = crossing.checks(|all| {
            misses(all, key);
            all.pending = Value::Null;
        });
        assert_eq!(
            told(&uncarried),
            "check:missed-fill",
            "{key}, no pending record"
        );
    }

    let rows = crossing.seeded(crossing.former().exercise.seed);
    let mut lacked = 0;
    for at in (keys as usize)..rows.acts.len() {
        let lacks = rows.acts[at];
        if lacks.op != Op::Invalidate {
            continue;
        }
        lacked += 1;
        let judged = crossing.checks(|all| rows.lays(all, (at, at), &[lacks.key]));
        withheld(
            &judged,
            &format!("key {} missed, and the first act", lacks.key),
        );

        let filled = |key: &u64| rows.filled(at, *key).is_some();
        let other = (0..keys).filter(filled).find(|key| *key != lacks.key);
        let missed = [lacks.key, other.expect("another filled key")];
        let judged = crossing.checks(|all| rows.lays(all, (at, at), &missed));
        assert_eq!(told(&judged), "check:missed-fill", "{at}: two");
        let inherited = &judged.1.unwrap()["inherited"];
        assert_eq!(inherited["excused"], json!([lacks.key]), "{at}");
        assert_eq!(inherited["missed"], json!([missed[1]]), "{at}");
    }
    assert!(lacked > 1, "{lacked} invalidations");
}

/// A fill of the second host ahead of the check puts that host's own values in the place of the former's. The standing
/// rules then owe the former's keys nothing and would pass with each of its fills lost, so the cycle is no result.
#[test]
fn a_fill_on_the_second_host_ahead_of_the_check_leaves_no_fill_of_the_former_to_judge() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let exercise = crossing.lays(&crossing.carried());
    let given = Given {
        takeover: Some(crossing.form),
        ..OWN
    };
    let connect =
        |_: &Exercise, _: &Pattern, opening: &Opening| Ok(Acknowledges(opening.session.unwrap()));
    // No owner lives here to count its acknowledgments, so the fill ends 1 at its limit, behind its last row.
    let mut now_us = 0;
    let mut clock = || {
        now_us += 60_000_000;
        Some(now_us)
    };
    let timing: Timing<'_> = (&mut clock, &mut |_| ());
    let mut out = Vec::new();
    let exit = filling(&exercise, own_euid(), &given, connect, timing, &mut out);
    assert_eq!(exit, 1);
    let (ledger, book) = Book::open(crossing.second().dir(), &exercise.header())
        .unwrap()
        .unwrap();
    drop(book);
    let (pattern, _) = exercise.loaded().unwrap();
    assert_eq!(ledger.lines.len(), pattern.acts().len());
    let versions: HashMap<u64, u64> = filled(&ledger).into_iter().collect();
    let judged = crossing.checks(|all| {
        for (key, answer) in (0..).zip(&mut all.answers) {
            let hit = |version: &u64| Replied::Hit {
                version: 0,
                bytes: pattern.content(key, *version),
                at_us: None,
                judged_error: false,
            };
            answer.replied = versions.get(&key).map_or(Replied::Miss, hit);
        }
        all.filled = true;
    });
    let first = crossing.rows();
    let first = filled(&first).first().expect("a filled key").0;
    withheld(&judged, &format!("the second host wrote key {first} ahead"));
    // A fill that ended ahead of its first row left the pattern record alone, and the key can hold its value.
    withheld(
        &crossing.checks(|_| {}),
        "cell-pattern stands on the second host",
    );
}

/// The arm `control` judges one tenure with no successor: it asks for no fence and lets the former's rule 6 pass over. A
/// check of the event `successor` that is given that word gives no pass, with the fence on record and with none. A hit of a
/// key that the former invalidated is a finding there as in the arm `event`.
#[test]
fn the_arm_control_gives_no_pass_to_a_takeover_of_the_second_host() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let controls = |all: &mut Carried| all.arm = Arm::Control;
    withheld(&crossing.checks(controls), "KESTRIKE_CELL_ARM is control");
    let dir = crossing.second().dir();
    let unfenced = without(dir, ("fence", 1), &|_| None, || crossing.checks(controls));
    withheld(&unfenced, "cell-fence.1 does not stand");
    let late = crossing.checks(|all| {
        controls(all);
        all.boundary.as_object_mut().unwrap().remove("silent");
        all.boundary["replies"] = json!([["fill", "acked"], ["get", "miss"]]);
    });
    withheld(&late, "KESTRIKE_CELL_ARM is control");
    let (pattern, _) = crossing.acts();
    let mut keys = 0..crossing.former().exercise.keys;
    let gone = keys.find(|key| pattern.fate(*key) == Fate::Invalidated);
    let gone = gone.expect("an invalidated key");
    for arm in [Arm::Control, Arm::Event] {
        let stale = crossing.checks(|all| {
            all.arm = arm;
            all.answers[gone as usize].replied = Replied::Hit {
                version: 0,
                bytes: pattern.content(gone, 1),
                at_us: None,
                judged_error: false,
            };
        });
        assert_eq!(told(&stale), "check:2", "{arm:?}");
    }
}

/// Each of these cycles holds by the standing rules, and its records contradict themselves, are another stream's than
/// `mark` read, are of a further stream of the tenure, which a boundary of an older `mark` can name by the record's own
/// digest, or show no fill of the former that the second host kept. None is a result.
#[test]
fn a_cycle_whose_records_contradict_themselves_or_show_no_kept_fill_is_no_result() {
    let crossing = Crossing::new(Form::Foreign, Plant::Aborts);
    let other = crossing.checks(|all| {
        all.apart = true;
        all.pending["ask"] = (all.pending["ask"].as_u64().unwrap() + 1).into();
    });
    withheld(&other, "is another one than mark read");
    let further = crossing.checks(|all| all.pending["first"] = 13.into());
    withheld(&further, "is of a further stream of its tenure");
    let changes: [(&str, Value); 3] = [
        ("form", 2.into()),
        ("first", 0.into()),
        ("started", "no digest".into()),
    ];
    for (member, value) in changes {
        let judged = crossing.checks(|all| all.pending[member] = value);
        withheld(&judged, "is no pending record");
    }
    // An overwrite asked behind the readback whose number it names, both of one tenure.
    let ask = |by: u64| {
        move |text: &str| {
            let mut record: super::records::Overwrite = serde_json::from_str(text).unwrap();
            record.of.ask = by;
            Some(line(&record))
        }
    };
    let later = |text: &str| {
        let mut record: super::records::Readback = serde_json::from_str(text).unwrap();
        record.overwrite_ask = 9;
        Some(line(&record))
    };
    let behind = without(crossing.second().dir(), ("overwrite", 1), &ask(9), || {
        crossing.changed("readback", &later)
    });
    withheld(&behind, "names the overwrite of ask 9");
    let own = crossing.second().dir().join("cell-pending.1");
    std::fs::write(&own, "{}\n").unwrap();
    withheld(&crossing.checks(|_| {}), "cell-pending.1");
    // A stream of the second host's own, and then one with no store and no ledger, as a start of the form `self` states it.
    let second = crossing.second().dir();
    let mut stream = crossing.carried().pending;
    let started = state::read(second, "cell-start.1").unwrap().unwrap();
    stream["started"] = sha256_of(started.as_bytes()).into();
    stream["session"] = standing(second, "open", 1).unwrap()["session"].clone();
    stream["run"] = crossing.second().base().run.clone().into();
    stream["cycle"] = crossing.second().base().cycle.into();
    let header = crossing.second().exercise.header();
    let own_ledger = serde_json::to_string(&header).unwrap() + "\n";
    stream["ledger"] =
        json!({"bytes": own_ledger.len(), "sha256": sha256_of(own_ledger.as_bytes())});
    let lays = |stream: &Value| {
        let stream: Pending = serde_json::from_value(stream.clone()).unwrap();
        std::fs::write(&own, line(&stream)).unwrap();
    };
    lays(&stream);
    assert_eq!(told(&crossing.checks(|_| {})), "pass", "its own stream");
    for member in ["store_files", "ledger"] {
        stream.as_object_mut().unwrap().remove(member);
    }
    lays(&stream);
    withheld(&crossing.checks(|_| {}), "no store_files or no ledger");
    std::fs::remove_file(own).unwrap();

    let ledger = std::fs::read(crossing.former().dir().join(LEDGER)).unwrap();
    let header = ledger
        .split_inclusive(|byte| *byte == b'\n')
        .next()
        .unwrap();
    let empty = crossing.checks(|all| {
        let reading = json!({"bytes": header.len(), "sha256": sha256_of(header)});
        for member in ["pending", "ledger"] {
            all.boundary[member] = reading.clone();
        }
        all.pending["ledger"] = reading;
        (all.boundary["last_seq"], all.boundary["last_acknowledged"]) = (Value::Null, Value::Null);
        all.boundary["invalidated"] = json!([]);
        all.ledger = header.to_vec();
        for answer in &mut all.answers {
            answer.replied = Replied::Miss;
        }
    });
    withheld(&empty, "holds no fill inside the boundary");
}

/// `probe` asks the former nothing and leaves the record as it stands where that is one of another cycle or start, and
/// where the ledger that it holds is not the one that `mark` read. A hit with no bytes is a get that the owner served.
/// Where the former's end does not read behind its replies, the replies are kept, and the record states that the reading
/// was refused: the check gives no pass over it, also behind two replies that pass by themselves.
#[test]
fn probe_asks_nothing_over_another_start_s_record_and_keeps_each_reply() {
    let crossing = Crossing::unmarked(Form::Foreign, Plant::Aborts);
    let dir = crossing.former().dir();
    assert_eq!(crossing.marks().0, 0);
    let marked = crossing.boundary().unwrap();
    type Change = fn(&mut Value);
    let rows: [(&str, Change); 7] = [
        ("the run", |record| record["run"] = "an-older-run".into()),
        ("the cycle", |record| record["cycle"] = 999.into()),
        ("the ordinal", |record| {
            record["former"]["ordinal"] = 2.into();
        }),
        ("the start record", |record| {
            record["former"]["started"] = digits("0").into();
        }),
        ("the reading", |record| {
            record["pending"]["sha256"] = digits("0").into();
        }),
        ("the last key", |record| {
            let key = record["last_acknowledged"]["key"].as_u64().unwrap();
            record["last_acknowledged"]["key"] = (key ^ 1).into();
        }),
        ("the invalidations", |record| {
            assert!(
                record["invalidated"]
                    .as_array_mut()
                    .unwrap()
                    .pop()
                    .is_some()
            );
        }),
    ];
    let late = || Some([Replied::Acked, Replied::Miss]);
    for (what, change) in rows {
        let changed = |text: &str| changing(text, change);
        let (ran, stands) = without(dir, ("boundary", 1), &changed, || {
            let stood = crossing.boundary();
            let ran = crossing.probes_as(Some(crossing.form), late());
            (ran, crossing.boundary() == stood)
        });
        assert_eq!((ran, stands), ((2, String::new()), true), "{what}");
    }
    assert_eq!(crossing.boundary(), Some(marked));

    let marked = |_: &str| Some(format!("{}\n", crossing.boundary().unwrap()));
    // A row in another spelling parses alike, and its bytes are none that `mark` read.
    let ledger = std::fs::read_to_string(dir.join(LEDGER)).unwrap();
    let spelled = ledger.replacen("{\"seq\":0", "{\"seq\": 0", 1);
    assert_ne!(spelled, ledger);
    std::fs::write(dir.join(LEDGER), &spelled).unwrap();
    assert_eq!(crossing.rows().lines.len(), ledger.lines().count() - 1);
    assert_eq!(crossing.probes(), (2, String::new()), "another spelling");
    std::fs::write(dir.join(LEDGER), &ledger).unwrap();

    let hit = Replied::Hit {
        version: 0,
        bytes: Vec::new(),
        at_us: None,
        judged_error: false,
    };
    without(dir, ("boundary", 1), &marked, || {
        let ran = crossing.probes_as(Some(crossing.form), Some([Replied::Refused, hit]));
        assert_eq!(ran.0, 0);
        let replies = json!([["fill", "refused"], ["get", "hit"]]);
        assert_eq!(crossing.boundary().unwrap()["replies"], replies);
        assert_eq!(told(&crossing.checks(|_| {})), "check:6");
    });
    // Another writer's entry in the place of the record that `probe` wrote stays.
    let (staged, theirs) = (dir.join("cell-boundary.1.tmp"), b"another writer's\n");
    let put = Cell::new(false);
    let observe = move |at| {
        if at == RecordStep::Rename && !put.replace(true) {
            std::fs::remove_file(&staged).unwrap();
            std::fs::write(&staged, theirs).unwrap();
        }
    };
    without(dir, ("boundary", 1), &marked, || {
        let (ran, _) = scripted_run(&[], observe, || crossing.probes());
        assert_eq!(ran, (1, String::new()));
        assert_eq!(std::fs::read(dir.join("cell-boundary.1")).unwrap(), theirs);
    });
    let unended = |text: &str| changing(text, |record| record["former_end"] = Value::Null);
    let end = dir.join("cell-end.1");
    let ended = std::fs::read(&end).unwrap();
    for directory in [true, false] {
        // The end leaves its place behind the look at the listener, which `probe` makes ahead of its first ask.
        let listening = |_: &Path| {
            std::fs::remove_file(&end).unwrap();
            match directory {
                true => std::fs::create_dir(&end).unwrap(),
                false => std::fs::write(&end, "{}\n").unwrap(),
            }
            Ok(true)
        };
        let owner = |session| Ok(Owner(session, late().unwrap().to_vec()));
        without(dir, ("boundary", 1), &unended, || {
            let ran = crossing.probes_by(Some(crossing.form), (&listening, owner));
            assert_eq!(ran, (1, String::new()), "the end does not read");
            let record = crossing.boundary().unwrap();
            assert_eq!(
                record["replies"],
                json!([["fill", "acked"], ["get", "miss"]])
            );
            assert_eq!(record["former_end"], Value::Null);
            assert!(record["former_end_refused"].is_string(), "{record}");
            assert_eq!(told(&crossing.checks(|_| {})), "check:6");
            assert_eq!(crossing.probes().0, 2, "a second probe");
        });
        match directory {
            true => std::fs::remove_dir(&end).unwrap(),
            false => std::fs::remove_file(&end).unwrap(),
        }
        std::fs::write(&end, &ended).unwrap();
    }
    // `mark` saw no end, the former answers `refused` and `miss`, and the end that then stands is another launch's. The two
    // replies alone pass the check, and `probe`'s exit stays on the former's host: the record says that the reading of the
    // end was refused, and the check gives no result over it.
    let other = Base {
        launch: Some(Launch {
            id: "b".repeat(32),
            state: (1, 1),
        }),
        ..crossing.former().base().clone()
    };
    let other = caused_end_record(&other, 1, &crossing.cause()).unwrap();
    let listening = |_: &Path| {
        std::fs::write(&end, &other).unwrap();
        Ok(true)
    };
    let owner = |session| Ok(Owner(session, vec![Replied::Refused, Replied::Miss]));
    without(dir, ("boundary", 1), &unended, || {
        let marked = crossing.boundary().unwrap();
        let ran = crossing.probes_by(Some(crossing.form), (&listening, owner));
        assert_eq!(ran, (1, String::new()), "the end is another launch's");
        let record = crossing.boundary().unwrap();
        let why = "cell-end.1 is of another launch than the open record of start 1";
        assert_eq!(
            (
                &record["replies"],
                &record["former_end"],
                record.get("silent")
            ),
            (
                &json!([["fill", "refused"], ["get", "miss"]]),
                &Value::Null,
                None
            )
        );
        assert_eq!(record["former_end_refused"], json!(why));
        let judged = crossing.checks(|_| {});
        withheld(&judged, "the reading of the former's end was refused");
        withheld(&judged, why);
        let unsaid = crossing.checks(|all| {
            let members = all.boundary.as_object_mut().unwrap();
            assert!(members.remove("former_end_refused").is_some());
        });
        assert_eq!(told(&unsaid), "pass", "the two replies with no such word");
        // The word is a text, and stands in a probed record that states no end.
        let read = |mut record: Value, change: &dyn Fn(&mut Value)| {
            change(&mut record);
            let read = boundary::Record::parse(&format!("{record}\n"));
            read.map(|record| record.former_end_refused)
        };
        let member = "the boundary record's former_end_refused";
        let placed = format!(
            "{member}: it stands in a probed record of a preempt that states no former_end, and nowhere else"
        );
        let clean = json!({"cause": null, "at": "2026-12-24T10:00:03Z"});
        assert_eq!(read(record.clone(), &|_| {}), Ok(Some(why.to_owned())));
        for (change, refusal) in [
            (json!(""), member),
            (json!(7), member),
            (Value::Null, member),
        ] {
            let changed = read(record.clone(), &|record| {
                record["former_end_refused"] = change.clone();
            });
            assert_eq!(changed, Err(refusal.to_owned()), "{change}");
        }
        let beside = read(record.clone(), &|record| {
            record["former_end"] = clean.clone()
        });
        assert_eq!(beside, Err(placed.clone()), "beside an end");
        let unprobed = read(marked, &|record| record["former_end_refused"] = why.into());
        assert_eq!(unprobed, Err(placed), "in the record that mark left");
        assert_eq!(crossing.probes().0, 2, "a second probe");
    });
    std::fs::write(&end, &ended).unwrap();
    // An owner that listened and whose channel ended at the connect was asked nothing, and did not end ahead of `probe`.
    let looks = Cell::new(0);
    let listening = |_: &Path| Ok(looks.replace(looks.get() + 1) == 0);
    let gone = |_| Err::<Owner, _>("the channel ended".to_owned());
    assert_eq!(
        crossing
            .probes_by(Some(crossing.form), (&listening, gone))
            .0,
        0
    );
    let record = crossing.boundary().unwrap();
    assert_eq!(
        (&record["replies"], &record["silent"]),
        (&json!([]), &json!("unanswered"))
    );
    withheld(&crossing.checks(|_| {}), "left unanswered");
}

/// The whole step passes in both forms, and the record states each member as the former's own files give it. The word of
/// the stream is told and judges nothing: a write that the preempt aborted, four writes with no other end than one that
/// the device refused or never gave, and a stream of conflicts alone each pass, the last as `not-shown`. A stream that
/// states no end, one that states no four writes together and one whose every write landed are no result: nothing there
/// shows that the preempt met it, and the report calls the first two `not-shown` as well. A check that took any conflict
/// for a write on its way would call the last pass `outstanding`.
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
        assert!(!gone.is_empty(), "the check has invalidations to print");
        let open = standing(dir, "open", 1).unwrap();
        let started = state::read(dir, "cell-start.1").unwrap().unwrap();
        let streamed = state::read(dir, "cell-pending.1").unwrap().unwrap();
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
                "stream": sha256_of(streamed.as_bytes()),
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
        // The code of the abort under the type of a command's own statuses is another status.
        let specific = (1 << 8) | aborted;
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
                "not-shown",
                9,
                json!([of(landed, 5), of(specific, 1), of(conflict, 3)]),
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
        for judged in [running, apart] {
            assert_eq!(judged.2["takeover"]["at_preempt"], json!("not-shown"));
        }
    }
}
