//! The holder's stop without hardware: what the last trial takes from the quiesce that ends the commands it is
//! still owed, and what the record and `RESULT` then hold.

use std::cell::Cell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::handoff::Handoff;
use super::super::reading::Word;
use super::super::session::{holding, pair, settle};
use super::super::stamp::{BLOCK, Stamp, UNIT};
use super::{Lines, MS, PLAN, Rig, status};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::storage::device::sim::{Fault, QuiesceMode, Stage};

/// How a run's stop meets the one write the device still keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The device serves the write inside the stop.
    Serves,
    /// The controller's reset proves the stop; the write has no terminal of the device.
    Resets,
    /// The device keeps the write past the stop's patience.
    Keeps,
}

/// What a stopped run left: the time its quiesce took where it was proven, whether its side ended at status 0,
/// the lines it said,
/// its record's lines, the commands its table still owns, and the write whose stamp the first block of the
/// region's second unit holds, by its sequence number.
struct Stopped {
    quiesced: Option<u64>,
    clean: bool,
    said: String,
    lines: Vec<Value>,
    pending: u32,
    stamped: Option<u64>,
}

/// A side's output that keeps each line for the rig and moves the rig's clock by a millisecond at each: a
/// line of the record that takes time on the side's clock.
struct Moving(Lines, Rc<Cell<u64>>);

impl std::io::Write for Moving {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.1.set(self.1.get() + MS);
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// [`stopped_saying`] with the side's lines on the rig's own output, at which the clock stands still.
fn stopped(stop: Stop) -> Stopped {
    stopped_saying(stop, false)
}

/// The holder's one trial at depth two through `holding`, `settle` and the side's end, as the case on the bound
/// volume runs them. Past the twentieth millisecond the first of its two writes ends with the preempt's abort
/// status and the second with success, in one poll, so the round that meets the fence sets one write up behind
/// the first refused completion, on the region's second unit. The device keeps that write past the collection's
/// thirty seconds, and the stop, whose patience is fifty milliseconds, meets it as `stop` says. Where `moving`,
/// the side's output is a [`Moving`] one.
fn stopped_saying(stop: Stop, moving: bool) -> Stopped {
    let (rig, [holder, _]) = Rig::new();
    let lines: Box<dyn std::io::Write> = match moving {
        true => Box::new(Moving(rig.lines.clone(), Rc::clone(&rig.pace.now))),
        false => Box::new(rig.lines.clone()),
    };
    let mut side = rig.side_saying(1, 9, PLAN, lines);
    let mut table = rig.table(holder, 2);
    let (device, stopping) = (rig.pace.devices[0].clone(), Rc::new(Cell::new(false)));
    let (served, mut fenced, mut kept) = (Rc::clone(&stopping), false, None);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        match (fenced, kept) {
            (false, _) if now > 20 * MS && ready.len() == 2 => {
                device.fault(ready[0], Fault::Status(status(PREEMPT_ABORTED)));
                fenced = true;
            }
            (true, None) => {
                kept = ready.first().copied();
                kept.iter().for_each(|write| device.hold(*write));
            }
            (true, Some(write)) if served.get() => device.release(write),
            _ => {}
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    let fault = owed.as_ref().and_then(|trial| trial.fault.as_deref());
    assert_eq!(fault, Some("the writer passed its deadline"));
    // Ahead of the stop the record holds the trial as it stands, under no word, and the side said no `TRIAL`.
    let (_, lines) = rig.record("holder");
    let [_, line] = lines.as_slice() else {
        panic!("a header and the trial ahead of the stop: {lines:?}");
    };
    let ahead = &line["ahead_of_stop"];
    let rows = ahead["writes"]["rows"].as_array().expect("the rows");
    let kept = rows.last().expect("the write behind the meeting");
    assert_eq!(
        (&ahead["word"], &kept[4], &kept[6]),
        (&json!("failure"), &json!("in-flight"), &json!(null))
    );
    assert_eq!(
        (rig.said().as_str(), table.report().pending),
        ("READY other-keys 0\n", 1)
    );
    stopping.set(stop == Stop::Serves);
    if stop == Stop::Resets {
        rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    }
    let quiesced = settle(&mut side, &mut table, owed, 50 * MS);
    let clean = side.end();
    // The region's second unit is the volume's third: blocks 8 to 11.
    let unit = rig.pace.devices[0].device(2 * UNIT as usize, BLOCK);
    let stamped = Stamp::at(&unit, 0).filter(|stamp| stamp.nonce == side.nonce);
    Stopped {
        quiesced,
        clean,
        said: rig.said(),
        lines: rig.record("holder").1,
        pending: table.report().pending,
        stamped: stamped.map(|stamp| stamp.sequence),
    }
}

/// A write set up behind the first refused completion that the device serves only inside the case's stop reaches
/// the record: its row has its end, the trial reads `landing` and is not counted, `RESULT` counts the landing,
/// and the side ends at a status other than 0. A stop that returns no success of the device gives the trial
/// none: with the stop proven by the controller's reset, and with the write kept past the stop's patience, the
/// row has no end and the trial reads `failure`. The unproven stop leaves the command with the table, for the
/// case to park with.
#[test]
fn a_write_the_device_serves_only_inside_the_stop_reads_landing_and_a_stop_without_one_gives_none()
{
    for stop in [Stop::Serves, Stop::Resets, Stop::Keeps] {
        let ended = stopped(stop);
        let (serves, proven) = (stop == Stop::Serves, stop != Stop::Keeps);
        // The quiesce's own time: one turn where the device serves the write, none where the reset proves the
        // stop at the first call, and no time of a quiesce that stayed unproven.
        let took = [Some(MS), Some(0), None][stop as usize];
        assert_eq!(
            (ended.quiesced, ended.clean, ended.pending),
            (took, false, u32::from(!proven)),
            "{stop:?}"
        );
        let [_, _, line, end] = ended.lines.as_slice() else {
            panic!("{stop:?}: a header, the trial ahead of the stop, the trial and an end");
        };
        // The one write set up behind the meeting is the trial's last, on block 8.
        let met = &line["writes"]["fence_met"];
        let (behind, at) = (met["behind"].as_u64(), met["at"].as_u64());
        let rows = line["writes"]["rows"].as_array().expect("the rows");
        let row = rows.last().expect("the write behind the meeting");
        assert_eq!(
            (row[0].as_u64(), rows.len() as u64, &row[1]),
            (behind, behind.map_or(0, |behind| behind + 1), &json!(8)),
            "{stop:?}"
        );
        let landed = serves.then_some(behind).flatten();
        let (class, word) = if serves {
            ("success", "landing")
        } else {
            ("in-flight", "failure")
        };
        assert_eq!(
            (&row[4], &line["word"], &line["writes"]["served_behind"]),
            (&json!(class), &json!(word), &json!(landed)),
            "{stop:?}: {row}"
        );
        // The served write's end is the stop's: later than the meeting and the collection's thirty seconds.
        let ended_at = row[6].as_u64();
        assert_eq!(ended_at.is_some() && row[5].is_string(), serves, "{row}");
        assert!(!serves || ended_at > at.map(|at| at + 30_000 * MS), "{row}");
        assert_eq!(line["fault"], json!("the writer passed its deadline"));
        // The device's bytes: the served write's stamp, or the stamp of the unit's last write ahead of it.
        let stamped = behind.map(|behind| behind - u64::from(!serves));
        assert_eq!(ended.stamped, stamped, "{stop:?}");
        let noted = line["notes"].as_array().expect("the trial's notes");
        let unproven = |note: &Value| {
            let note = note[1].as_str().expect("a note's words");
            note == "the stop's quiesce stayed unproven: Draining { outstanding: 1 }"
        };
        assert_eq!(noted.iter().any(unproven), !proven, "{noted:?}");
        let counts = if serves {
            "counted=0 apart=0 landing=1 failure=0"
        } else {
            "counted=0 apart=0 landing=0 failure=1"
        };
        let counted: Vec<&str> = counts.split(' ').collect();
        assert_eq!(end["counts"], json!(counted), "{stop:?}");
        let said = &ended.said;
        let trial = format!("READY other-keys 0\nTRIAL other-keys 0 {word} writes=");
        let result = format!("\nRESULT other-keys {counts} record-sha256=");
        assert!(said.starts_with(&trial) && said.contains(&result), "{said}");
        let landing = behind.map(|behind| {
            format!("\nLANDING other-keys 0 block=8 sequence={behind} served behind the first refused completion\n")
        });
        let landing = landing.expect("the meeting's place");
        assert_eq!(said.contains(&landing), serves, "{said}");
        assert_eq!(said.contains("LANDING"), serves, "{said}");
    }
}

/// The stop's first part returns the quiesce's own time and none of the time its trial's line took. The side's
/// output moves the clock by a millisecond at each line, and the stop's first part says the trial's `TRIAL` and
/// its `LANDING` behind its quiesce: the record's end line, which follows them, stands two milliseconds behind
/// the served write's terminal. The quiesce took one turn to that terminal, and one turn is what the stop's
/// first part returns for the stop of the driver to take from its patience.
#[test]
fn the_stops_first_part_returns_the_time_of_its_quiesce_and_none_of_its_trials_line() {
    let ended = stopped_saying(Stop::Serves, true);
    let [_, _, line, end] = ended.lines.as_slice() else {
        panic!("a header, the trial ahead of the stop, the trial and an end");
    };
    let rows = line["writes"]["rows"].as_array().expect("the rows");
    let served = rows.last().and_then(|row| row[6].as_u64());
    let closed = end["end"]["clocks"]["monotonic_ns"].as_u64();
    assert_eq!(
        served.map(|served| served + 2 * MS),
        closed,
        "the premise: the trial's two lines moved the clock behind the quiesce"
    );
    assert_eq!(ended.quiesced, Some(MS));
}

/// A reservation command past its step's deadline is a command the trial is still owed: the trial is kept back
/// as a write's is, and the stop that ends the command by the controller's reset leaves a note of it in the
/// trial's line, with no write and no word but `failure`.
#[test]
fn a_reservation_command_the_stop_ends_is_a_note_of_its_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 1);
    // The first Report's completion never comes.
    rig.registry.borrow_mut().budget = Some(0);
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 1, pair(2));
    let fault = owed.as_ref().and_then(|trial| trial.fault.as_deref());
    assert_eq!(fault, Some("Report { not_before: 0 } passed its deadline"));
    assert_eq!((rig.said().as_str(), table.report().pending), ("", 1));
    rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    assert_eq!(settle(&mut side, &mut table, owed, 50 * MS), Some(0));
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let (_, lines) = rig.record("holder");
    let [_, ahead, line, _] = lines.as_slice() else {
        panic!("a header, the trial ahead of the stop, the trial and an end: {lines:?}");
    };
    let noted = line["notes"].as_array().expect("the trial's notes");
    let ended = |note: &Value| {
        let note = note[1].as_str().expect("a note's words");
        note.starts_with("at the stop: the writer met Reservation { ")
            && note.contains("status: None")
    };
    assert!(noted.iter().any(ended), "{noted:?}");
    assert_eq!(ahead["ahead_of_stop"]["notes"], json!([]));
    let rows = [
        &ahead["ahead_of_stop"]["writes"]["rows"],
        &line["writes"]["rows"],
    ];
    assert_eq!((rows, &line["word"]), ([&json!([]); 2], &json!("failure")));
    assert_eq!(
        (table.report().pending, rig.said().contains("LANDING")),
        (0, false)
    );
}

/// A run of one trial of the holder, whose two writes the fence aborts past the twentieth millisecond, through
/// its loop, its quiesce and its end, with the word's margin `margin`. Where `worded`, the issuer's word on the
/// trial stands in the record directory from the fence on. Returns the record's lines, whether the side ended
/// at status 0, and the count of reservation commands the holder sent.
fn last_trial(worded: bool, margin: u64) -> (Vec<Value>, bool, usize) {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.inputs.word = margin;
    let mut table = rig.table(holder, 2);
    let word = Handoff {
        trial: 0,
        seed: 9,
        holders: vec![side.nonce],
        issuer: 0x15,
        read: Word::Counted,
    };
    let file = rig.dir.join(Handoff::file_name(word.issuer, 0));
    let (device, mut fenced) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if now > 20 * MS && !fenced && ready.len() == 2 {
            fenced = true;
            for write in ready {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            if worded {
                std::fs::write(&file, format!("{}\n", word.line())).unwrap();
            }
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    assert!(
        owed.is_none(),
        "every command of the trial has its terminal"
    );
    assert_eq!(settle(&mut side, &mut table, None, 50 * MS), Some(0));
    let clean = side.end();
    let sent = rig.registry.borrow().log.len();
    (rig.record("holder").1, clean, sent)
}

/// The nanoseconds between the meeting that `trial` holds and the time of `line`, a line with clocks.
fn behind(trial: &Value, line: &Value) -> Option<u64> {
    let met = trial["writes"]["fence_met"]["at"].as_u64()?;
    Some(line["clocks"]["monotonic_ns"].as_u64()? - met)
}

/// The holder's stop follows its last meeting by no less than the window and five seconds, and the issuer's
/// word on its last trial. A run of one trial, whose two writes the fence aborts past the twentieth
/// millisecond, reads `counted`, and the issuer's word on it stands in the record directory from the fence on:
/// the holder finds it at its first look, the window and five seconds behind the meeting, and its record takes
/// a `word_ahead_of_stop` line that names the trial and holds the word whole. The end line, written ahead of
/// the stop, stands at that same time, and the side ends at status 0.
#[test]
fn the_holders_stop_follows_its_last_meeting_by_the_window_and_five_seconds() {
    let (lines, clean, _) = last_trial(true, 60_000 * MS);
    let [_, line, found, end] = lines.as_slice() else {
        panic!("a header, one trial, the word ahead of the stop and an end: {lines:?}");
    };
    let word = &found["word_ahead_of_stop"];
    let named = word["word"].as_str().expect("the word whole");
    assert!(
        named.starts_with("WORD other-keys 0 seed=0x0000000000000009 holder=0x"),
        "{named}"
    );
    assert_eq!(word["trial"], json!(0));
    let waited = Some(PLAN.0 + 5_000 * MS);
    assert_eq!(
        (&line["word"], behind(line, word), behind(line, &end["end"])),
        (&json!("counted"), waited, waited)
    );
    assert!(clean, "a counted trial ends the side at status 0");
}

/// A holder whose last trial's word does not come still takes its stop. With no word of the issuer in the
/// record directory, the holder waits the window and five seconds and looks through the word's margin of six
/// seconds. It then returns to its stop: its record takes one `unadmitted` line, a look's 10 ms behind the
/// margin's end, that names the trial past the plan's last and why, the end line follows it, the holder has
/// sent the four commands of its one take, and the side ends at a status other than 0.
#[test]
fn a_holder_with_no_word_on_its_last_trial_takes_its_stop_behind_the_margin_and_ends_unclean() {
    let (lines, clean, sent) = last_trial(false, 6_000 * MS);
    let [_, line, unadmitted, end] = lines.as_slice() else {
        panic!("a header, one trial, an unadmitted line and an end: {lines:?}");
    };
    let stopped = &unadmitted["unadmitted"];
    let why = "no word of the issuer on trial 0 for this run stood in the record directory 6000 ms behind \
               the window's end; 0 files under that trial's name held none";
    assert_eq!(
        (&stopped["trial"], &stopped["why"]),
        (&json!(1), &json!(why))
    );
    let waited = Some(PLAN.0 + 6_010 * MS);
    assert_eq!(
        (
            &line["word"],
            behind(line, stopped),
            behind(line, &end["end"])
        ),
        (&json!("counted"), waited, waited)
    );
    assert_eq!(sent, 4, "the holder sent a command behind its one take");
    assert!(!clean, "a word that did not come ends the side unclean");
}
