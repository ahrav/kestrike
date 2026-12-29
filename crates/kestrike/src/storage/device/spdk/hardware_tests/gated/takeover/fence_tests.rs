//! Cases of the fence record, of the command `successor` and of the armed check.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::super::super::cell::commands::{self, Seen, own_euid};
use super::super::super::cell::exercise::{Exercise, record_name};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Arm;
use super::super::super::cell::sim::{CYCLE, RUN};
use super::super::super::cell::state;
use super::super::super::cell::tools::hex;
use super::super::commands_tests::{custody, rebooted};
use super::super::crash::{Timing, checking};
use super::super::crash_tests::{Cycle, fill, tagged, tenure_over, untouched};
use super::super::instants::{Given, line};
use super::super::owner_tests::{Doubled, shape};
use super::super::successor::{Report, Row};
use super::commands::{overwrite, pending, readback, successor};
use super::disk::{Kept, Recorder};
use super::disk_tests::{
    CONFLICT, Handle, LANDED, OWN, SESSION, STEPPED_US, armed, asks, passed, picked, roomy, turn,
};
use super::fence::{Command, Fence, Issuer, Kind};
use super::form::{Form, lodged};
use super::records::{Act, Of, Raw};
use super::verdict::Taken;
use crate::bind::authority_tests::owner_setup;
use crate::failover::evidence::{Pair, Registrant};
use crate::storage::gate_fixture::{encode_report, foreign, own};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CommandToken, Disk, PoolKind, ReportError, ReservationCommand};

fn row(pair: Pair, holder: bool) -> Row {
    let Issuer { host_id, key } = pair.into();
    Row {
        cntlid: 1,
        holder,
        host_id,
        key,
    }
}

fn command(kind: Kind, keys: (Option<Pair>, Option<Pair>), rows: Option<Vec<Row>>) -> Command {
    let key = |pair: Option<Pair>| pair.map(|pair| pair.key.encode());
    Command {
        kind,
        issuer: own().into(),
        current: key(keys.0),
        next: key(keys.1),
        status: Some(Raw::Nvme(0)),
        report: rows.map(|rows| Report {
            generation: 7,
            reservation: 2,
            rows,
        }),
    }
}

/// A restart's fence: a Report that shows the own pair holding, the Preempt-and-Abort that names the own key, and a
/// Report that shows the own pair alone holding.
fn restart() -> Vec<Command> {
    let report = || command(Kind::Report, (None, None), Some(vec![row(own(), true)]));
    let preempt = command(Kind::PreemptAndAbort, (Some(own()), Some(own())), None);
    vec![report(), preempt, report()]
}

fn fence(commands: Vec<Command>) -> Fence {
    Fence {
        of: Of {
            form: FORM,
            run: RUN.to_owned(),
            cycle: CYCLE,
            ordinal: 2,
            session: SESSION,
            ask: 1,
        },
        commands,
        serving: 0,
        lost: None,
    }
}

/// Each row takes one thing from a restart's fence, and the refusal names what the fence then lacks, with the first
/// command that did not succeed. A rule that read the preempt's presence alone, any Report, or any holder of the
/// last one would pass one of them. A refused command ahead of a whole sequence is none of them.
#[test]
fn a_fence_is_a_result_only_with_an_own_preempt_that_succeeded_between_two_reports() {
    let judged = |change: &dyn Fn(&mut Vec<Command>)| {
        let mut commands = restart();
        change(&mut commands);
        fence(commands).preempted()
    };
    let refused = |what: &str| Err(format!("the fence of start 2 holds no {what}"));
    let acquire = |status: Raw| Command {
        status: Some(status),
        ..command(Kind::Acquire, (Some(own()), None), None)
    };
    assert_eq!(judged(&|_| ()), Ok(()));
    let ahead = |all: &mut Vec<Command>| all.insert(0, acquire(Raw::Nvme(0x83 << 1)));
    assert_eq!(
        judged(&ahead),
        Ok(()),
        "a refused command ahead of the sequence"
    );
    let with_another = |all: &mut Vec<Command>| {
        let registrant = row(foreign(), false);
        all[2].report.as_mut().unwrap().rows.push(registrant);
    };
    assert_eq!(
        judged(&with_another),
        Ok(()),
        "a registrant that holds nothing"
    );
    let preempt = "Preempt-and-Abort that names the own key and succeeded";
    assert_eq!(judged(&|all| drop(all.remove(1))), refused(preempt));
    let conflict = format!("{preempt}: its command 2, PreemptAndAbort, ended with Nvme(262)");
    assert_eq!(
        judged(&|all| all[1].status = Some(Raw::Nvme(262))),
        refused(&conflict)
    );
    let unended = format!("{preempt}: its command 2, PreemptAndAbort, ended with no terminal");
    assert_eq!(judged(&|all| all[1].status = None), refused(&unended));
    let another = |all: &mut Vec<Command>| all[1].next = Some(foreign().key.encode());
    assert_eq!(judged(&another), refused(preempt));
    let plain = |all: &mut Vec<Command>| all[1].kind = Kind::PreemptEnded;
    assert_eq!(judged(&plain), refused(preempt));
    let ahead = "Report ahead of its Preempt-and-Abort";
    assert_eq!(judged(&|all| drop(all.remove(0))), refused(ahead));
    let behind = "last Report that shows the own pair alone holding";
    assert_eq!(judged(&|all| drop(all.pop())), refused(behind));
    let rows: [&dyn Fn(&mut Report); 5] = [
        &|report| report.reservation = 1,
        &|report| report.rows[0].holder = false,
        &|report| report.rows[0].host_id = hex(&[2; 16]),
        &|report| report.rows[0].key += 1,
        &|report| report.rows.push(row(foreign(), true)),
    ];
    for (at, change) in rows.into_iter().enumerate() {
        let changed = |all: &mut Vec<Command>| change(all[2].report.as_mut().unwrap());
        assert_eq!(judged(&changed), refused(behind), "row {at}");
    }
}

/// The disk states each reservation command of the open in its order, with the keys of its payload and its raw
/// status, gives each Report that succeeded its rows, and counts a Report behind the gate pass as a serving one.
/// The first of those that does not show the own pair holding stands under `lost` and no later one replaces it.
#[test]
fn the_fence_record_holds_each_command_of_the_open_and_the_first_serving_report_with_no_own_hold() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let kept = Kept::default();
    let mut disk = Recorder::new(inner.clone(), own(), armed(&setup, 0), &arena, kept);
    let buffer = arena.acquire(PoolKind::Maintenance).unwrap();
    let memory = buffer.range(4096).unwrap();
    let mut issued = 0;
    let mut ran = |disk: &mut Recorder<'_, Handle>, command, status| {
        issued += 1;
        let token = CommandToken::from_raw(issued << 16);
        // SAFETY: The driver reads and writes no memory for a reservation command.
        unsafe { disk.submit_reservation(token, command, memory) }.unwrap();
        inner.ends(token, status);
        assert_eq!(picked(disk, 8).len(), 1);
    };
    let registrant = |pair, holder| Registrant {
        cntlid: 1,
        holder,
        pair,
    };
    let held = encode_report(2, &[registrant(own(), true)]);
    let gone = encode_report(2, &[registrant(foreign(), true)]);
    let unread = Err(ReportError::Unchecked);
    let (key, report) = (own().key, ReservationCommand::Report { not_before: 3 });
    ran(&mut disk, ReservationCommand::Register { new: key }, LANDED);
    ran(&mut disk, report, CONFLICT);
    ran(&mut disk, report, LANDED);
    assert_eq!(
        disk.check_reservation_report(&encode_report(0, &[registrant(own(), false)])),
        unread
    );
    ran(
        &mut disk,
        ReservationCommand::Acquire { current: key },
        LANDED,
    );
    ran(&mut disk, report, LANDED);
    assert_eq!(disk.check_reservation_report(&held), unread);
    passed(&mut disk);
    let mut served = |disk: &mut Recorder<'_, Handle>, bytes: &[u8]| {
        ran(disk, report, LANDED);
        assert_eq!(disk.check_reservation_report(bytes), unread);
        STEPPED_US.get()
    };
    let stated = |disk: &mut Recorder<'_, Handle>, ask: u64| -> Value {
        let read = || state::read(dir, &record_name("fence", 1)).unwrap();
        asks(dir, ask, Act::Fence);
        turn(&disk.desk);
        let before = read();
        picked(disk, 8);
        assert_eq!(read(), before, "a pick publishes no record");
        turn(&disk.desk);
        serde_json::from_str(&read().unwrap()).unwrap()
    };
    let (own_key, own_host) = (key.encode(), "01".repeat(16));
    let rows = |host_id: &str, key: u64, holder: bool| json!([{"cntlid": 1, "holder": holder, "host_id": host_id, "key": key}]);
    let listed = |kind: u8, rows: Value| json!({"generation": 0, "type": kind, "rows": rows});
    let command = |kind: &str, keys: [Option<u64>; 2], status: u16, report: Value| {
        json!({
            "kind": kind, "issuer": {"host_id": own_host, "key": own_key},
            "current": keys[0], "next": keys[1], "status": {"nvme": status}, "report": report,
        })
    };
    let mut expected = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "session": SESSION, "ask": 1,
        "commands": [
            command("register", [None, Some(own_key)], 0, Value::Null),
            command("report", [None; 2], 0x83 << 1, Value::Null),
            command("report", [None; 2], 0, listed(0, rows(&own_host, own_key, false))),
            command("acquire", [Some(own_key), None], 0, Value::Null),
            command("report", [None; 2], 0, listed(2, rows(&own_host, own_key, true))),
        ],
        "serving": 1, "lost": null,
    });
    served(&mut disk, &held);
    assert_eq!(stated(&mut disk, 1), expected);
    let foreign_key = foreign().key.encode();
    expected["ask"] = json!(2);
    expected["serving"] = json!(4);
    served(&mut disk, &held);
    let at_us = served(&mut disk, &gone);
    served(&mut disk, &encode_report(0, &[]));
    expected["lost"] = json!({
        "at_us": at_us,
        "report": listed(2, rows(&"02".repeat(16), foreign_key, true)),
    });
    assert_eq!(stated(&mut disk, 2), expected);
}

/// What a command of a tenure gave: its exit and its output.
type Run = (i32, String);

fn ran(command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32) -> Run {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = command(timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

fn succeeded(exercise: &Exercise) -> Run {
    ran(|timing, out| successor(exercise, (own_euid(), Form::Own), timing, out))
}

/// `checked` runs the gated check of start `ordinal` in `arm` and returns its exit, the `RESULT` it printed and the
/// report that stands behind it.
fn checked(exercise: &Exercise, arm: Arm, taking: Option<Form>, ordinal: u64) -> Checked {
    let mut exercise = exercise.clone();
    exercise.arm = arm;
    let dir = exercise.base.state.clone();
    let seen = Seen {
        boot: None,
        host_time: false,
    };
    let seams = (commands::answering, commands::remote);
    let mut out = Vec::new();
    let by = (own_euid(), taking);
    let exit = checking(exercise, by, &seen, seams, &mut clock_us, &mut out);
    let report = state::read(&dir, &record_name("check", ordinal)).unwrap();
    let result = tagged(&String::from_utf8(out).unwrap(), "RESULT");
    let report = report.map_or(Value::Null, |text| serde_json::from_str(&text).unwrap());
    (exit, result, report)
}

type Checked = (i32, Option<Value>, Value);

fn standing(dir: &Path, kind: &str, ordinal: u64) -> Option<Value> {
    let text = state::read(dir, &record_name(kind, ordinal)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

/// `without` runs `act` while the record of `kind` stands as `change` leaves it, or gone for a null value, and puts
/// the record back behind it.
fn without<T>(
    dir: &Path,
    (kind, ordinal): (&str, u64),
    change: &dyn Fn(&str) -> Option<String>,
    act: impl FnOnce() -> T,
) -> T {
    let name = record_name(kind, ordinal);
    let stood = state::read(dir, &name).unwrap().expect("the record");
    match change(&stood) {
        Some(text) => state::publish(dir, &name, text.as_bytes()).unwrap(),
        None => std::fs::remove_file(dir.join(&name)).unwrap(),
    }
    let done = act();
    state::publish(dir, &name, stood.as_bytes()).unwrap();
    done
}

/// A cycle of the form `self`: the former fills, keeps its writes out and is killed, and the same host starts again.
/// The first tenure preempted nothing, so its `successor` prints no line. The restart's prints its fence, and the
/// check is a result whose one report holds the records. In the tenure of the restart each record is then taken
/// away or changed in turn: the arm `event` withholds the result or fails it by the record's own rule, and the arm
/// `control` keeps the standing verdict beside each. A pending record of the restart itself stands all along and
/// takes the former's place in none of them. A failed record of an earlier start fails the later start's check.
#[test]
fn an_armed_check_is_a_result_only_behind_the_restart_s_fence_and_fails_by_the_extents_that_differ()
{
    let cycle = Cycle::new();
    let (exercise, dir) = (&cycle.exercise, cycle.dir());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let commands = |kill: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        let unmade = succeeded(exercise);
        let streamed = ran(|timing, out| {
            pending(
                exercise,
                (own_euid(), Form::Own),
                shape().bytes,
                timing,
                out,
            )
        });
        kill.store(true, Ordering::Release);
        (unmade, streamed.0)
    };
    let rigs = (&mut rig, &mut doubled);
    let (former, lines, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(lines, ((1, String::new()), 0), "{former:?}");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    rig.grant = Some(12);
    let gone = |_: &str| None;
    let unequal = |text: &str| Some(text.replacen("\"equal\":true", "\"equal\":false", 1));
    let conflict = |text: &str| {
        let mut fence: Fence = serde_json::from_str(text).unwrap();
        let preempts = |command: &&mut Command| command.kind == Kind::PreemptAndAbort;
        let preempt = fence.commands.iter_mut().find(preempts);
        preempt.expect("the restart's preempt").status = Some(Raw::Nvme(0x83 << 1));
        Some(line(&fence))
    };
    let commands = |_: &AtomicBool| {
        let fenced = succeeded(exercise);
        let written = ran(|timing, out| {
            overwrite(
                exercise,
                (own_euid(), Form::Own),
                shape().bytes,
                timing,
                out,
            )
        });
        let reread = ran(|timing, out| {
            readback(
                exercise,
                (own_euid(), Form::Own),
                (shape().bytes, 0),
                timing,
                out,
            )
        });
        assert_eq!((fenced.0, written.0, reread.0), (0, 0, 0), "{fenced:?}");
        let as_start = |text: String, from: &str, to: &str| {
            let (from, to) = (format!("\"ordinal\":{from}"), format!("\"ordinal\":{to}"));
            text.replacen(&from, &to, 1)
        };
        let laid = |kind: &str, ordinal: u64, text: String| {
            state::publish(dir, &record_name(kind, ordinal), text.as_bytes()).unwrap();
        };
        let text = |kind: &str, ordinal| state::read(dir, &record_name(kind, ordinal)).unwrap();
        laid(
            "pending",
            2,
            as_start(text("pending", 1).unwrap(), "1", "2"),
        );
        let check = |arm| checked(exercise, arm, OWN.takeover, 2);
        let whole = check(Arm::Event);
        assert_eq!(
            checked(exercise, Arm::Event, None, 2).0,
            2,
            "a check with no word"
        );
        type Change<'c> = &'c dyn Fn(&str) -> Option<String>;
        let rows: [((&str, u64), Change<'_>); 7] = [
            (("fence", 2), &gone),
            (("fence", 2), &conflict),
            (("pending", 1), &gone),
            (("overwrite", 2), &|_| Some("{}\n".to_owned())),
            (("overwrite", 2), &unequal),
            (("readback", 2), &unequal),
            (("readback", 2), &gone),
        ];
        let arms = [Arm::Event, Arm::Control];
        let judged =
            rows.map(|(of, change)| arms.map(|arm| without(dir, of, change, || check(arm))));
        let both = without(dir, ("overwrite", 2), &unequal, || {
            without(dir, ("readback", 2), &unequal, || check(Arm::Event))
        });
        let earlier = unequal(&text("readback", 2).unwrap()).unwrap();
        laid("readback", 1, as_start(earlier, "2", "1"));
        let earlier = check(Arm::Event);
        std::fs::remove_file(dir.join(record_name("readback", 1))).unwrap();
        (fenced.1, whole, judged, both, earlier)
    };
    let rigs = (&mut rig, &mut doubled);
    let (second, done, _) = tenure_over(&cycle, rigs, (2, &OWN), untouched(), commands);
    let (fenced, whole, judged, both, earlier) = done;
    assert_eq!(
        (second.open, &second.stopped),
        (Opened::Warm, &Stopped::Clean),
        "{second:?}"
    );
    let fence = standing(dir, "fence", 2);
    assert_eq!(tagged(&fenced, "SUCCESSOR"), fence);
    let own_key = own().key.encode();
    let commands = fence.as_ref().unwrap()["commands"].as_array().unwrap();
    let shown = commands
        .iter()
        .map(|command| (&command["kind"], &command["status"]));
    let kinds = ["report", "preempt-and-abort", "report"].map(Value::from);
    let landed = json!({"nvme": 0});
    assert_eq!(
        shown.collect::<Vec<_>>(),
        kinds.each_ref().map(|kind| (kind, &landed))
    );
    let keys = [&commands[1]["current"], &commands[1]["next"]];
    assert_eq!(keys, [&json!(own_key); 2]);
    let (exit, result, report) = whole;
    assert_eq!(
        (exit, &result.unwrap()["ok"]),
        (0, &json!(true)),
        "{report}"
    );
    let taken = json!({
        "form": "self", "fence": fence,
        "pending": [standing(dir, "pending", 1), standing(dir, "pending", 2)],
        "overwrite": [standing(dir, "overwrite", 2)], "readback": [standing(dir, "readback", 2)],
    });
    assert_eq!(report["takeover"], taken);
    assert_eq!(report["result"]["ok"], true);
    let withheld = "withheld".to_owned();
    let read = |(exit, result, report): &Checked| {
        let printed = result.as_ref().unwrap_or(&Value::Null);
        assert_eq!(
            &report["result"], printed,
            "one report, with the verdict that was printed"
        );
        match result {
            Some(result) if result["ok"] == true => (*exit, "holds".to_owned()),
            Some(result) => (*exit, result["reason_code"].as_str().unwrap().to_owned()),
            None => (*exit, withheld.clone()),
        }
    };
    let event: Vec<_> = judged.iter().map(|[event, _]| read(event)).collect();
    let expected = [
        (1, "withheld"),
        (1, "withheld"),
        (1, "withheld"),
        (1, "withheld"),
        (0, "check:overwrite"),
        (0, "check:readback"),
        (0, "holds"),
    ];
    assert_eq!(event, expected.map(|(exit, word)| (exit, word.to_owned())));
    assert_eq!(read(&both), (0, "check:overwrite".to_owned()));
    assert_eq!(
        read(&earlier),
        (0, "check:readback".to_owned()),
        "an earlier start's record"
    );
    let reasons = [0, 1, 2, 3].map(|at: usize| judged[at][0].2["no_result"].as_str().unwrap());
    let named = [
        "cell-fence.2",
        "PreemptAndAbort",
        "pending record",
        "cell-overwrite.2",
    ];
    for (reason, name) in reasons.into_iter().zip(named) {
        assert!(reason.contains(name), "{name}: {reason}");
    }
    for [_, control] in &judged {
        assert_eq!(read(control), (0, "holds".to_owned()), "{}", control.2);
    }
    let reports = std::fs::read_dir(dir).unwrap().filter(|entry| {
        let name = entry.as_ref().unwrap().file_name();
        name.to_string_lossy().starts_with("cell-check")
    });
    assert_eq!(reports.count(), 1, "no second report of the check");
}

/// The arm `control` runs `start`, `fill`, `pending`, `overwrite`, `check` and `readback` in one tenure on the first
/// host, in each form: the check asks no fence record and keeps the standing verdict, and the report states the
/// records that stand. The arm `event` withholds the result of the same tenure.
#[test]
fn the_control_arm_judges_one_tenure_of_each_form_by_the_standing_rules_alone() {
    for form in [Form::Own, Form::Foreign, Form::Refused] {
        let mut cycle = Cycle::new();
        cycle.exercise.arm = Arm::Control;
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        let given = Given {
            takeover: Some(form),
            ..OWN
        };
        let by = (own_euid(), form);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &given), (0, String::new()));
            let streamed = ran(|timing, out| pending(exercise, by, shape().bytes, timing, out));
            let written = ran(|timing, out| overwrite(exercise, by, shape().bytes, timing, out));
            let control = checked(exercise, Arm::Control, Some(form), 1);
            let event = checked(exercise, Arm::Event, Some(form), 1);
            let reread = ran(|timing, out| readback(exercise, by, (shape().bytes, 0), timing, out));
            ([streamed.0, written.0, reread.0], control, event)
        };
        let rigs = (&mut rig, &mut doubled);
        let (tenured, done, _) = tenure_over(&cycle, rigs, (1, &given), untouched(), commands);
        assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
        let (exits, (control, result, report), (event, withheld, _)) = done;
        assert_eq!(
            (exits, control, event),
            ([0; 3], 0, 1),
            "{form:?}: {report}"
        );
        assert_eq!(
            (&result.unwrap()["ok"], withheld),
            (&json!(true), None),
            "{form:?}"
        );
        let taken = json!({
            "form": form.word(), "fence": null, "pending": [standing(dir, "pending", 1)],
            "overwrite": [standing(dir, "overwrite", 1)], "readback": [],
        });
        assert_eq!(report["takeover"], taken, "{form:?}");
    }
}

/// A hit with other bytes is a failure whatever the takeover's records show: with no record standing the verdict of
/// rule 1 or 2 is kept beside the refusal, and any other verdict is withheld.
#[test]
fn a_standing_failure_of_rule_1_or_2_stands_ahead_of_a_missing_fence() {
    let cycle = Cycle::new();
    let exercise = &cycle.exercise;
    let ruled = |ok: bool, code: &str, refused: Value| {
        let result = json!({"ok": ok, "reason_code": code});
        let report = json!({"result": result, "refused": refused});
        let clock = "{}".to_owned();
        Taken::of(exercise, 1, Form::Own).ruled(report, Ok((result, clock)))
    };
    for code in ["check:1", "check:2"] {
        let (report, verdict) = ruled(false, code, Value::Null);
        let kept = verdict.map(|(result, _)| result["reason_code"].clone());
        assert_eq!(kept, Ok(json!(code)));
        let refused = report["refused"].as_str().unwrap();
        assert!(
            refused.starts_with("cell-fence.1 does not stand"),
            "{refused}"
        );
        assert_eq!(report["result"]["reason_code"], code);
        let (report, _) = ruled(false, code, json!("the crash's"));
        assert_eq!(report["refused"], "the crash's", "an earlier refusal stays");
    }
    for (ok, code) in [(false, "check:3"), (true, "held")] {
        let (report, verdict) = ruled(ok, code, Value::Null);
        assert!(verdict.is_err(), "{code}: {report}");
        assert_eq!(report["result"], Value::Null);
    }
}

/// The successor of the forms `foreign` and `refused` is the second host's. The helper refuses both by name, the
/// command `successor` and the crash's check ask it (held as text, since no case without root runs a command to its
/// end), and the gated check of the writes record refuses every form.
#[test]
fn the_first_host_s_successor_and_check_refuse_the_forms_of_the_second_host() {
    let commands = include_str!("commands.rs");
    let asked = "        own(Some(by.1))?;\n        Ok(successor(exercise, by, timing, out))\n";
    assert_eq!(commands.matches(asked).count(), 1);
    let asked = "        if exercise.arm == Arm::Event {\n            takeover::own(taking)?;\n";
    assert_eq!(include_str!("../crash.rs").matches(asked).count(), 1);
    assert_eq!(
        [None, Some(Form::Own)].map(super::commands::own),
        [Ok(()), Ok(())]
    );
    for form in [Form::Foreign, Form::Refused] {
        let refused = super::commands::own(Some(form)).unwrap_err();
        let named = format!("KESTRIKE_CELL_TAKEOVER: {}: ", form.word());
        assert!(refused.starts_with(&named), "{refused}");
    }
    for word in ["self", "foreign", "refused", "another"] {
        let var = |name: &str| (name == "KESTRIKE_CELL_TAKEOVER").then(|| word.into());
        assert_eq!(super::super::check::check_command(&var), 2, "{word}");
    }
    // With no word that check takes a cycle of no form alone.
    let mut cycle = custody::Cycle::new();
    cycle.started(1);
    let unarmed = || super::commands::unarmed(&cycle.var(), own_euid());
    assert_eq!(unarmed(), Ok(()));
    lodged(&cycle.base(), 1, Some(Form::Own)).unwrap();
    let refused = unarmed().unwrap_err();
    assert!(
        refused.contains("start 1 of the cycle was given self"),
        "{refused}"
    );
}
