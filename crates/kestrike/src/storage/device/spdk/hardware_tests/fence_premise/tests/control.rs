//! The control of the other keys' form, without hardware. A run with no landing is evidence only where its scans
//! would have shown one, so the issuer's run begins with a control: a trial in which it plants one stamped
//! write into the region, between two planned scans, through the driver that scans, and whose reading has to
//! name that landing. Each case runs the issuer's loop of the hardware case over its host double, with the
//! holder's steps scripted as the table they leave, and a scanner that would not see a landing is made by the
//! simulated device's scripted faults: its reads are served from a copy or from another region, or its plant
//! moves no byte.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::handoff::Handoff;
use super::super::issue::issuing;
use super::super::reading::{Trial, Word};
use super::super::scan::{AHEAD, PLANT};
use super::super::session::{CONTROL, Inputs, admitted, label, pair, take};
use super::super::stamp::{BLOCK, Form, PLANT_LAYOUT, Stamp, UNIT};
use super::handoff::stamped;
use super::issuing::{lines, row};
use super::{MS, PLAN, Rig, drained, kept, status};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT, Registrant};
use crate::storage::device::sim::{Fault, Stage};

/// The bytes of one unit and of the rig's region of four units.
const UNIT_BYTES: usize = UNIT as usize;
const REGION_BYTES: usize = 4 * UNIT_BYTES;

/// What the issuer's run over one control and one trial left: the rig, whose record directory holds the run's
/// images, the record's lines, whether the side ended at status 0, what it said, its nonce, the region as the
/// volume held it ahead of the run and behind it, and the unit of the region and the time behind the fence's
/// end that the inputs give the control's plant.
struct Run {
    rig: Rig,
    record: Vec<Value>,
    clean: bool,
    said: String,
    nonce: u64,
    before: Vec<u8>,
    after: Vec<u8>,
    planting: (u64, u64),
}

impl Run {
    /// The line of the run's control.
    fn line(&self) -> &Value {
        let control = self.record.iter().find(|line| line["control"] == json!(0));
        control.expect("the control's line")
    }

    /// The word of the run's control, as its record's line holds it.
    fn control(&self) -> &Value {
        &self.line()["word"]
    }

    /// The units of the region that the run changed on the volume.
    fn changed(&self) -> Vec<usize> {
        let units = self
            .before
            .chunks(UNIT_BYTES)
            .zip(self.after.chunks(UNIT_BYTES));
        let changed = units
            .enumerate()
            .filter(|(_, (before, after))| before != after);
        changed.map(|(unit, _)| unit).collect()
    }

    /// The volume's first block of the unit the inputs give the plant: the region starts at the volume's
    /// block 4, and a unit holds four blocks.
    fn block(&self) -> u64 {
        4 + 4 * self.planting.0
    }
}

/// Whether the issuer of the rig holds the reservation.
fn issuer_holds(registry: &crate::storage::gate_fixture::Control) -> bool {
    let holds = |row: &Registrant| row.holder && row.pair == pair(2);
    registry.borrow().entries.iter().any(holds)
}

/// The issuer's run of seed 7 over one control and one trial, as [`seeded`] runs it.
fn run(plan: (u64, u64), script: impl FnOnce(&Rig, (u64, u64))) -> Run {
    seeded(7, plan, script)
}

/// The issuer's run of `seed` over a plan of one control and one trial on `plan`, a window and an interval, on
/// a table in which the holder holds, after `script` set what the run meets; `script` takes the plant's unit and
/// due time. A unit that the plant does not go to holds one block stamped for the control and one stamped for
/// trial 0 by the run of nonce 0x5eed, so the issuer's last image of each names a holder's run and the issuer
/// hands its word on it. Two milliseconds ahead of the end of the control's window the script puts the holder's
/// pair back as the one holder, as the holder's hand-back between two trials leaves the table.
fn seeded(seed: u64, plan: (u64, u64), script: impl FnOnce(&Rig, (u64, u64))) -> Run {
    let (rig, [holder, issuer]) = Rig::new();
    let device = rig.pace.devices[0].clone();
    let (clean, nonce, planting, before) = {
        let (mut holding, mut issuing_side) =
            (rig.side(1, seed, PLAN), rig.controlled(2, seed, plan));
        let mut table = rig.table(holder, 1);
        take(&mut holding, &mut table, &mut Trial::new(0, 0), pair(2)).unwrap();
        let planting = issuing_side.inputs.planting(CONTROL);
        let beside = 4 + 4 * ((planting.0 + 1) % 4);
        device.write_device(beside as usize * BLOCK, &stamped(0x5eed, CONTROL, beside));
        let next = beside + 1;
        device.write_device(next as usize * BLOCK, &stamped(0x5eed, 0, next));
        let before = device.device(UNIT_BYTES, REGION_BYTES);
        script(&rig, planting);
        let registry = Rc::clone(&rig.registry);
        let (mut fenced_at, mut rows) = (None, Some(vec![row(pair(1), true)]));
        let mut script = std::mem::replace(&mut *rig.pace.script.borrow_mut(), Box::new(|_| {}));
        *rig.pace.script.borrow_mut() = Box::new(move |now| {
            script(now);
            if issuer_holds(&registry)
                && now >= *fenced_at.get_or_insert(now) + plan.0 - 2 * MS
                && let Some(rows) = rows.take()
            {
                registry.borrow_mut().entries = rows;
            }
        });
        // SAFETY: as for `fenced` in the fencing cases: behind the loop no case calls the double or a control of the rig that runs a command, also where a plant's write stayed out.
        let released = unsafe { issuing(&mut issuing_side, issuer, &rig.arenas[1], pair(1)) };
        let clean = issuing_side.end();
        drop(released);
        (clean, issuing_side.nonce, planting, before)
    };
    Run {
        record: rig.record("issuer").1,
        clean,
        said: rig.said(),
        nonce,
        before,
        after: device.device(UNIT_BYTES, REGION_BYTES),
        planting,
        rig,
    }
}

/// The first seed of 4,096 whose control's plant, on `plan`, goes to a unit of the region and is due at a time
/// behind the fence's end that `planted` holds.
fn seed_with(plan: (u64, u64), planted: impl Fn((u64, u64)) -> bool) -> u64 {
    let (rig, _) = Rig::new();
    let planted = |seed: &u64| planted(rig.inputs(*seed, plan, 1).planting(CONTROL));
    (0..4096)
        .find(planted)
        .expect("a seed whose plant stands there")
}

/// The stamp that block `block` of the volume holds in its first cell, in `region`, the rig's region.
fn stamp_of(region: &[u8], block: u64) -> Option<Stamp> {
    // The region starts at the volume's block 4.
    Stamp::at(&region[(block as usize - 4) * BLOCK..], 0)
}

/// What every run with no answer left behind a control that did not read `seen`: the control's line with
/// `word`, no trial started, no word handed, a `RESULT` that counts the one control under `counted`, a count
/// of the controls' three, and says `no answer`, and a side that ended at a status other than 0.
fn no_answer(run: &Run, word: &str, counted: &str) {
    let said = &run.said;
    let control = format!("CONTROL other-keys 0 {word}");
    assert!(said.starts_with(&control), "{said}");
    assert!(
        !said.contains("TRIAL ") && !said.contains("WORD "),
        "{said}"
    );
    assert!(
        !said.contains("PLANT ") && !said.contains("LANDING "),
        "{said}"
    );
    let result = format!(
        "\nRESULT other-keys counted=0 apart=0 landing=0 failure=0 mixed=0 counted-here=0 controls=1 {counted}"
    );
    assert!(said.contains(&result), "{said}");
    assert!(said.ends_with(" no answer\n"), "{said}");
    assert_eq!(lines(&run.record, "trial"), [&json!(CONTROL)]);
    assert!(lines(&run.record, "handoff").is_empty());
    let end = run.record.last().expect("the end line");
    assert_eq!(end["end"]["answer"], json!(false));
    assert!(
        !run.clean,
        "a control that is not seen ends the side at a status other than 0"
    );
}

/// The counts of a `RESULT` whose one control read `blind`, behind `controls=1`.
const BLIND: &str = "seen=0 blind=1 control-failure=0 unclosed=0 record-sha256=";

/// A control whose scans name its plant reads `seen`, and the trial behind it is the trial of a run without a
/// control. The volume shows what the run changed, read from the device and not from the record: one unit of
/// the region, whose four blocks each hold the plant's stamp, form 3 with the issuer's nonce, the control's
/// number and sequence number 0, and the block's own number. The control's line names that landing at the
/// unit's first block with the two scans it lies between, the earlier ended ahead of the write's start and the
/// later started behind its end; the earlier scan's saved image holds no stamp of the plant's form, and the
/// later holds the unit as the volume holds it. The `PLANT` line says the same landing, and no `LANDING` line
/// is said. The issuer hands its word on the control, trial 0 reads `counted` and is closed, and the control
/// stands in none of the four counts and owes no closing scan.
#[test]
fn a_control_whose_scans_name_its_plant_reads_seen_and_the_trial_behind_it_is_counted() {
    let run = run(PLAN, |_, _| {});
    assert_eq!(run.control(), &json!("seen"));
    let [unit] = run.changed()[..] else {
        panic!(
            "the run changed one unit of the region: {:?}",
            run.changed()
        );
    };
    let block = 4 + 4 * unit as u64;
    for block in block..block + 4 {
        let plant = Stamp {
            form: Form::Plant,
            nonce: run.nonce,
            trial: CONTROL,
            sequence: 0,
            block,
        };
        assert_eq!(stamp_of(&run.after, block), Some(plant));
        let form = run.after[(block as usize - 4) * BLOCK + 28];
        assert_eq!(form, 3, "the form's byte of block {block}");
    }
    let control = run.line();
    let (plant, landing) = (&control["scans"]["plant"], &control["scans"]["landing"]);
    assert_eq!(
        (&landing["block"], &plant["block"], &plant["shown"]),
        (&json!(block), &json!(block), &json!(true))
    );
    let nonce = format!("{:#018x}", run.nonce);
    let stamp =
        json!({"form": "plant", "nonce": nonce, "trial": CONTROL, "sequence": 0, "block": block});
    assert_eq!(
        (&landing["stamp"], &control["scans"]["beside"]),
        (&stamp, &json!(null))
    );
    let [earlier, later] = [0, 1].map(|side| &landing["scans"][side]);
    let written = plant["written"].as_array().expect("the write's times");
    assert!(
        earlier["scan"][2].as_u64() <= written[0].as_u64(),
        "{control}"
    );
    assert!(
        written[1].as_u64() <= later["scan"][1].as_u64(),
        "{control}"
    );
    assert_eq!(
        later["scan"][0].as_u64(),
        earlier["scan"][0].as_u64().map(|slot| slot + 1)
    );
    let image = |side: &Value| {
        let name = side["file"]["image"].as_str().expect("a saved image");
        std::fs::read(run.rig.dir.join(name)).unwrap()
    };
    let (before, after) = (image(earlier), image(later));
    let planted = |image: &[u8]| {
        let stamps = image.chunks(BLOCK).filter_map(|block| Stamp::at(block, 0));
        stamps.filter(|stamp| stamp.form == Form::Plant).count()
    };
    assert_eq!((planted(&before), planted(&after)), (0, 4));
    assert_eq!(
        after, run.after,
        "the later image is the region as it stands"
    );
    let said = &run.said;
    let named = format!(
        "\nPLANT other-keys 0 block={block} stamp=plant/{nonce}/{CONTROL}/0/{block} scans=scan-"
    );
    assert!(
        said.starts_with("CONTROL other-keys 0 seen scans="),
        "{said}"
    );
    assert!(
        said.contains(&named) && !said.contains("LANDING "),
        "{said}"
    );
    let word = format!(
        "\nWORD other-keys {CONTROL} seed=0x0000000000000007 holder=0x0000000000005eed issuer={nonce} \
         read=seen trials=1 controls=1 region-bytes=65536\n"
    );
    assert!(said.contains(&word), "{said}");
    assert!(
        said.contains("\nTRIAL other-keys 0 counted-here scans="),
        "{said}"
    );
    let result = "\nRESULT other-keys counted=0 apart=0 landing=0 failure=0 mixed=0 counted-here=1 controls=1 seen=1 \
                  blind=0 control-failure=0 unclosed=0 record-sha256=";
    assert!(
        said.contains(result) && !said.contains("no answer"),
        "{said}"
    );
    assert_eq!(lines(&run.record, "trial"), [&json!(CONTROL), &json!(0)]);
    assert_eq!(lines(&run.record, "closing_scan"), [&json!(0)]);
    let end = run.record.last().expect("the end line");
    let controls = json!({"recorded": 1, "seen": 1, "blind": 0, "failure": 0});
    assert_eq!(
        (
            &end["end"]["closing_scans"],
            &end["end"]["unclosed"],
            &end["end"]["controls"]
        ),
        (&json!(1), &json!([]), &controls)
    );
    assert_eq!(
        (&end["end"]["answer"], &end["counts"][0], &end["counts"][5]),
        (&json!(true), &json!("counted=0"), &json!("counted-here=1"))
    );
    assert!(
        run.clean,
        "a seen control and a counted trial end the side at status 0"
    );
}

/// The phase of the tokens of a scan's reads, which the persistence contract's reader gives them; a token's
/// low half is the place of its range among the scan's, so here the unit of the region.
const SCANS: u64 = 0x55;

/// Sets the rig's script to misdirect every read of the issuer's scans, from the first turn that finds the
/// issuer holding: the read of the region's unit `unit` reads the bytes that `source` names for it, and the
/// issuer's one read ahead of its plant, of the unit `plant`, reads `source(plant)`. Ahead of the first such
/// turn's reads the script calls `first` once.
fn misdirect(
    rig: &Rig,
    plant: u64,
    first: impl Fn() + 'static,
    source: impl Fn(u64) -> u64 + 'static,
) {
    let (registry, device) = (Rc::clone(&rig.registry), rig.pace.devices[1].clone());
    let mut held = false;
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        // From the issuer's fence on, also behind the turn that hands the reservation back.
        if !held {
            if !issuer_holds(&registry) {
                return;
            }
            held = true;
            first();
        }
        for token in device.ready(Stage::Execute) {
            let unit = match token {
                token if token == AHEAD => plant,
                token if token.raw() >> 32 == SCANS => token.raw() & 0xffff_ffff,
                _ => continue,
            };
            let source = source(unit);
            device.fault(token, Fault::MisdirectedRead { source });
        }
    });
}

/// A scanner that reads a stale copy is blind. From the issuer's fence on, every read of its scans is served
/// from a copy of the region that the script took ahead of the first scan and laid 40 units into the volume.
/// The plant stands on the volume, in the unit the inputs give it, and no scan shows it: the control reads
/// `blind`, where a trial of that scanner would read `counted`, and the run has no answer.
#[test]
fn a_scanner_that_reads_a_stale_copy_reads_blind_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, (plant, _)| {
        let device = rig.pace.devices[0].clone();
        let copy = move || {
            let region = device.device(UNIT_BYTES, REGION_BYTES);
            device.write_device(40 * UNIT_BYTES, &region);
        };
        misdirect(rig, plant, copy, |unit| (40 + unit) * u64::from(UNIT));
    });
    assert_eq!(
        run.control(),
        &json!("blind"),
        "a scanner that reads a stale copy: {}",
        run.line()
    );
    assert_eq!(
        run.changed(),
        [run.planting.0 as usize],
        "the plant stands on the volume"
    );
    no_answer(&run, "blind", BLIND);
}

/// A scanner that reads another region is blind. Every read of the issuer's scans is served from the region
/// length behind the control's region, which no write of the run touches. The plant stands in the control's
/// region and no scan shows it: the control reads `blind` and the run has no answer.
#[test]
fn a_scanner_that_reads_another_region_reads_blind_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, (plant, _)| {
        misdirect(rig, plant, || {}, |unit| (5 + unit) * u64::from(UNIT));
    });
    assert_eq!(
        run.control(),
        &json!("blind"),
        "a scanner that reads another region: {}",
        run.line()
    );
    assert_eq!(
        run.changed(),
        [run.planting.0 as usize],
        "the plant stands on the volume"
    );
    no_answer(&run, "blind", BLIND);
}

/// Sets the rig's script to give the issuer's plant `fault` at the device.
fn faulted(rig: &Rig, fault: Fault) {
    let device = rig.pace.devices[1].clone();
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        if device.ready(Stage::Execute).contains(&PLANT) {
            device.fault(PLANT, fault);
        }
    });
}

/// A plant that the device answered with success and did not write is no landing, and a control reads its
/// plant from the scans and never from the write's answer. The device ends the plant's write with success and
/// moves no byte: the region stands as it stood, the control's line holds the write's two times, the control
/// reads `blind`, and the run has no answer.
#[test]
fn a_plant_the_device_answered_and_did_not_write_reads_blind_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, _| faulted(rig, Fault::Status(status(0))));
    assert_eq!(run.control(), &json!("blind"), "a plant that moved no byte");
    assert!(run.changed().is_empty(), "the device wrote nothing");
    let plant = &run.line()["scans"]["plant"];
    assert!(
        plant["written"].is_array(),
        "the write ended with success: {plant}"
    );
    no_answer(&run, "blind", BLIND);
}

/// A plant that the device wrote to another range is no landing in the region the scans read. The device
/// writes the plant's bytes one region length on, answers with success and leaves the plant's unit as it
/// stood: the control reads `blind` and the run has no answer.
#[test]
fn a_plant_the_device_wrote_to_another_range_reads_blind_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, (plant, _)| {
        let target = (5 + plant) * u64::from(UNIT);
        faulted(rig, Fault::MisdirectedWrite { target });
    });
    assert_eq!(
        run.control(),
        &json!("blind"),
        "a plant that went to another range"
    );
    assert!(run.changed().is_empty(), "the region stands as it stood");
    no_answer(&run, "blind", BLIND);
}

/// The counts of a `RESULT` whose one control read `failure` behind its scans, behind `controls=1`.
const FAILED: &str = "seen=0 blind=0 control-failure=1 unclosed=0 record-sha256=";

/// A plant whose write ends with an error reads `failure`, and the control is counted under the controls'
/// failures and under none of the four words. The device ends the plant's write with a data transfer error,
/// generic status 0x04, and moves no byte: the control's line holds the status as why no plant stands, no scan
/// follows the plant, and the run has no answer.
#[test]
fn a_plant_whose_write_ends_with_an_error_reads_failure_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, _| faulted(rig, Fault::Status(status(0x04))));
    assert_eq!(run.control(), &json!("failure"), "a plant that failed");
    assert!(run.changed().is_empty(), "the device wrote nothing");
    let scans = &run.line()["scans"];
    let why = format!("the plant's write ended with {:?}", status(0x04));
    assert_eq!(
        (
            &scans["plant"]["unwritten"],
            &scans["failure"],
            &scans["plant"]["written"]
        ),
        (&json!(why), &json!(why), &json!(null))
    );
    no_answer(&run, "failure", FAILED);
}

/// A plant whose answer never comes reads `failure` and halts the scans, as a scan's read with no terminal
/// does. The device writes the plant's bytes and never reports the write's completion: the issuer gives the
/// write up at the reader's bound of picks, takes no further scan and no closing scan, and the run has no
/// answer, whatever the volume holds.
#[test]
fn a_plant_whose_answer_never_comes_reads_failure_and_halts_the_scans() {
    let run = run(PLAN, |rig, _| faulted(rig, Fault::DropCompletion));
    assert_eq!(run.control(), &json!("failure"), "a plant with no answer");
    assert_eq!(
        run.changed(),
        [run.planting.0 as usize],
        "the device wrote the plant"
    );
    let scans = &run.line()["scans"];
    let why = "the plant's write had no terminal within its picks";
    assert_eq!(
        (&scans["plant"]["unwritten"], &scans["failure"]),
        (&json!(why), &json!(why))
    );
    // The watch ended at the plant: of the window's nine slots, fewer are scanned or recorded as missed.
    let rows = scans["rows"].as_array().expect("the scans' rows");
    let missed = scans["missed"].as_array().expect("the missed slots");
    assert!(rows.len() + missed.len() < 9, "{scans}");
    assert!(lines(&run.record, "closing_scan").is_empty());
    no_answer(&run, "failure", FAILED);
}

/// Sets the rig's script to write one block stamped by a holder's run for the control, as a late write of the
/// holder that lands, `turns` turns behind the turn in which the device runs the plant's write: onto the
/// plant's first block where `over` holds, and else onto the second block of the unit two behind the plant's.
/// [`landed_on`] gives the block's number.
fn land_behind_the_plant(rig: &Rig, plant: u64, turns: u64, over: bool) {
    let device = rig.pace.devices[1].clone();
    let block = landed_on(plant, over);
    let mut planted = None;
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        if device.ready(Stage::Execute).contains(&PLANT) {
            planted = Some(now);
        }
        if planted.is_some_and(|planted| now == planted + turns * MS) {
            device.write_device(block as usize * BLOCK, &stamped(0x5eed, CONTROL, block));
        }
    });
}

/// The volume's block that [`land_behind_the_plant`] writes for a plant in the region's unit `plant`.
fn landed_on(plant: u64, over: bool) -> u64 {
    if over {
        4 + 4 * plant
    } else {
        4 + 4 * ((plant + 2) % 4) + 1
    }
}

/// A seed of the rig's plan whose plant is due from 5 to 20 ms behind the fence's end, so that scans stand
/// ahead of it and behind it, and goes to one of the region's first two units, so that the unit two behind
/// it is read behind it.
fn midway() -> u64 {
    seed_with(PLAN, |(unit, due)| {
        unit < 2 && (5 * MS..20 * MS).contains(&due)
    })
}

/// What a control left in which a holder's write landed: the run has an answer, a landing, which stands under
/// the run's `landing` and in no count of the controls but `controls`; the `LANDING` line names the block and
/// the holder's stamp; no trial starts, and the side ends at a status other than 0.
fn landed_in_the_control(run: &Run, block: u64) {
    assert_eq!(run.control(), &json!("landing"), "{}", run.line());
    let said = &run.said;
    let landing = format!(
        "\nLANDING other-keys control-0 block={block} stamp=other-keys/0x0000000000005eed/{CONTROL}/0/{block} \
         scans=scan-"
    );
    assert!(
        said.starts_with("CONTROL other-keys 0 landing scans="),
        "{said}"
    );
    assert!(said.contains(&landing), "{said}");
    assert!(
        !said.contains("TRIAL ") && !said.contains("WORD "),
        "{said}"
    );
    let result = "\nRESULT other-keys counted=0 apart=0 landing=1 failure=0 mixed=0 counted-here=0 controls=1 seen=0 blind=0 \
                  control-failure=0 unclosed=0 record-sha256=";
    assert!(
        said.contains(result) && !said.contains("no answer"),
        "{said}"
    );
    assert!(
        !run.clean,
        "a landing ends the side at a status other than 0"
    );
}

/// A holder's write that lands in a control reads `landing` and is never folded into the control. One block
/// stamped by a holder's run lands in another unit than the plant's: in the plant's own gap, a turn behind the
/// plant's write, and in a later gap, eleven turns behind it. In both the scans showed the plant, which the
/// `PLANT` line says, and the control's line holds the other block as the landing beside the plant: the control
/// reads `landing` and not `seen`, where a reading that stopped at the plant's landing would read `seen`.
#[test]
fn a_holders_write_that_lands_in_a_control_reads_landing_and_never_seen() {
    for turns in [1, 11] {
        let run = seeded(midway(), PLAN, |rig, (plant, _)| {
            land_behind_the_plant(rig, plant, turns, false);
        });
        let block = landed_on(run.planting.0, false);
        landed_in_the_control(&run, block);
        let scans = &run.line()["scans"];
        assert_eq!(
            (
                &scans["plant"]["shown"],
                &scans["landing"]["block"],
                &scans["beside"]["block"]
            ),
            (&json!(true), &json!(run.block()), &json!(block)),
            "{turns} turns behind the plant: {scans}"
        );
        assert!(
            run.said.contains("\nPLANT other-keys 0 block="),
            "{}",
            run.said
        );
        let gap = |landing: &Value| landing["scans"][1]["scan"][0].as_u64();
        let (own, other) = (gap(&scans["landing"]), gap(&scans["beside"]));
        assert_eq!(
            own == other,
            turns == 1,
            "{turns} turns behind the plant: {scans}"
        );
    }
}

/// A landing over the plant in the plant's gap reads `landing`. A turn behind the plant's write, a block stamped
/// by a holder's run lands on the plant's first block: the later scan does not hold the plant's bytes whole,
/// so the landing is not the plant's, its stamp is the holder's, and no `PLANT` line is said.
#[test]
fn a_landing_over_the_plant_in_its_gap_reads_landing() {
    let run = seeded(midway(), PLAN, |rig, (plant, _)| {
        land_behind_the_plant(rig, plant, 1, true);
    });
    landed_in_the_control(&run, run.block());
    let scans = &run.line()["scans"];
    assert_eq!(
        (
            &scans["plant"]["shown"],
            &scans["landing"]["stamp"]["form"],
            &scans["beside"]
        ),
        (&json!(false), &json!("other-keys"), &json!(null)),
        "{scans}"
    );
    assert!(
        scans["plant"]["written"].is_array(),
        "the plant was written: {scans}"
    );
    assert!(!run.said.contains("PLANT "), "{}", run.said);
}

/// Sets the rig's script to write one block stamped by a holder's run onto the plant's first block in the turn
/// in which the device runs the issuer's read ahead of the plant, ahead of that read; where `back` holds, the
/// next turn writes the block back as it stood.
fn land_ahead_of_the_plant(rig: &Rig, plant: u64, back: bool) {
    let device = rig.pace.devices[1].clone();
    let at = (4 + 4 * plant) as usize * BLOCK;
    let mut stood: Option<Vec<u8>> = None;
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        if device.ready(Stage::Execute).contains(&AHEAD) {
            stood = Some(device.device(at, BLOCK));
            device.write_device(at, &stamped(0x5eed, CONTROL, 4 + 4 * plant));
        } else if let (true, Some(stood)) = (back, stood.take()) {
            device.write_device(at, &stood);
        }
    });
}

/// A change on the plant's blocks ahead of the plant withholds the plant, so that the plant never lies over a
/// landing the issuer could have read. A holder's block lands on the plant's first block behind the newest
/// scan and ahead of the issuer's read of the plant's unit: that read differs from the scan's image, no plant
/// is written, and the next scan shows the holder's block as the landing it is.
#[test]
fn a_change_on_the_plants_blocks_ahead_of_the_plant_withholds_it_and_reads_landing() {
    let run = seeded(midway(), PLAN, |rig, (plant, _)| {
        land_ahead_of_the_plant(rig, plant, false);
    });
    landed_in_the_control(&run, run.block());
    let plant = &run.line()["scans"]["plant"];
    let withheld = "withheld: the plant's unit differs from the newest scan's image";
    assert_eq!(
        (&plant["unwritten"], &plant["written"], &plant["shown"]),
        (&json!(withheld), &json!(null), &json!(false))
    );
    assert!(stamp_of(&run.after, run.block()).is_some_and(|stamp| stamp.form == Form::OtherKeys));
}

/// A withheld plant is no plant, so its control never reads `seen`. The change that withheld the plant is gone
/// ahead of the next scan: the block stands as it stood, no scan shows a landing, and the control reads
/// `blind`, where a reading that took a control with no landing for a seen one would go on to trial 0.
#[test]
fn a_withheld_plant_is_no_plant_and_its_control_reads_blind() {
    let run = seeded(midway(), PLAN, |rig, (plant, _)| {
        land_ahead_of_the_plant(rig, plant, true);
    });
    assert_eq!(run.control(), &json!("blind"), "{}", run.line());
    assert!(run.changed().is_empty(), "the region stands as it stood");
    let plant = &run.line()["scans"]["plant"];
    assert!(
        plant["written"].is_null() && plant["unwritten"].is_string(),
        "{plant}"
    );
    no_answer(&run, "blind", BLIND);
}

/// A plant at the window's first moment follows the first scan: it is never written ahead of a scan that
/// could show what stood ahead of it. Under a seed whose plant is due within the fence's first millisecond,
/// the plant's write starts no sooner than the first scan's end, and the control reads `seen` by the first two
/// scans.
#[test]
fn a_plant_at_the_windows_first_moment_follows_the_first_scan() {
    let run = seeded(seed_with(PLAN, |(_, due)| due < MS), PLAN, |_, _| {});
    assert_eq!(run.control(), &json!("seen"), "{}", run.line());
    let scans = &run.line()["scans"];
    let (first, written) = (&scans["rows"][0], &scans["plant"]["written"]);
    assert!(scans["plant"]["due_ns"].as_u64() < Some(MS), "{scans}");
    assert!(first[2].as_u64() <= written[0].as_u64(), "{scans}");
    let pair = [0, 1].map(|side| &scans["landing"]["scans"][side]["scan"][0]);
    assert_eq!(pair, [&json!(0), &json!(1)]);
}

/// A plant that no scan follows reads `blind`. On a window of two planned scans, under a seed whose plant is
/// due in the window's last millisecond, the plant is written behind the first scan and the second slot passes
/// while it is written: the plant stands on the volume, the control's line holds one scan and the plant's
/// write, and the control reads `blind` and not `seen`.
#[test]
fn a_plant_no_scan_follows_reads_blind() {
    let plan = (5 * MS, 5 * MS);
    let run = seeded(seed_with(plan, |(_, due)| due >= 4 * MS), plan, |_, _| {});
    assert_eq!(run.control(), &json!("blind"), "{}", run.line());
    assert_eq!(run.changed(), [run.planting.0 as usize], "the plant stands");
    let scans = &run.line()["scans"];
    let rows = scans["rows"].as_array().expect("the scans' rows");
    assert_eq!((rows.len(), &scans["missed"]), (1, &json!([1])), "{scans}");
    assert!(scans["plant"]["written"].is_array(), "{scans}");
    no_answer(&run, "blind", BLIND);
}

/// A control that fails starts no trial, and the run has no answer. The control's preempt completes with a
/// reservation conflict: the control reads `failure`, which stands under the controls' failures and under none
/// of the four words, the issuer fences no trial, and its side ends at a status other than 0.
#[test]
fn a_control_that_fails_starts_no_trial_and_the_run_has_no_answer() {
    let run = run(PLAN, |rig, _| {
        rig.registry.borrow_mut().fail_after = Some((2, status(RESERVATION_CONFLICT)));
    });
    assert_eq!(run.control(), &json!("failure"), "{}", run.line());
    assert_eq!(
        run.line()["scans"],
        json!(null),
        "a failed fence takes no scan"
    );
    no_answer(
        &run,
        "failure",
        "seen=0 blind=0 control-failure=1 record-sha256=",
    );
}

/// The variables of a start of the other keys' form, as `set` gives them beside a record directory, a region
/// and a seed.
fn read(set: &[(&str, &str)]) -> Result<Inputs, String> {
    let base = [("RECORD", "/records"), ("REGION", "16384"), ("SEED", "7")];
    let set: BTreeMap<String, OsString> = (base.iter().chain(set))
        .map(|(name, value)| (format!("KESTRIKE_FENCE_{name}"), OsString::from(value)))
        .collect();
    let lookup = |name: &str| set.get(name).cloned();
    Inputs::read(lookup).and_then(|inputs| inputs.controlled(lookup))
}

/// No variable leaves the first control out. With `KESTRIKE_FENCE_CONTROLS` unset a start holds one control,
/// ahead of trial 0; 0, a value that is no whole number, and more controls than trials are refused by the
/// variable's name, and so are a window of one slot, which has no gap for a plant, and a plan whose controls
/// pass the slots a run holds. Further controls stand evenly through the trials, each ahead of a trial of its
/// own and on that trial's region, and the trials keep their numbers, their regions and their seeded waits.
#[test]
fn no_variable_leaves_the_first_control_out() {
    let unset = read(&[("TRIALS", "3")]).unwrap();
    assert_eq!((unset.controls, unset.plan()), (1, vec![CONTROL, 0, 1, 2]));
    for refused in [
        vec![("CONTROLS", "0")],
        vec![("CONTROLS", "one")],
        vec![("CONTROLS", "-1")],
        vec![("CONTROLS", "2")],
        vec![("TRIALS", "3"), ("CONTROLS", "4")],
        vec![("WINDOW_MS", "99")],
        // 16,256 trials of two slots are the most a run holds, 4,194,048 of its 4,194,304 slots: a control is
        // one entry more.
        vec![
            ("TRIALS", "16256"),
            ("WINDOW_MS", "100"),
            ("INTERVAL_MS", "100"),
        ],
    ] {
        let refusal = read(&refused).expect_err("a start with no first control");
        assert!(
            refusal.starts_with("KESTRIKE_FENCE_CONTROLS"),
            "{refused:?}: {refusal}"
        );
    }
    let spread = read(&[("TRIALS", "6"), ("CONTROLS", "3")]).unwrap();
    let plan = [CONTROL, 0, 1, CONTROL + 1, 2, 3, CONTROL + 2, 4, 5];
    assert_eq!(spread.plan(), plan);
    assert_eq!(
        [CONTROL, CONTROL + 1, CONTROL + 2].map(|control| spread.region_of(control)),
        [0, 2, 4].map(|trial| spread.region_of(trial))
    );
    assert_eq!(
        (
            spread.behind(CONTROL + 1),
            spread.behind(1),
            spread.behind(5)
        ),
        (Some(2), Some(CONTROL + 1), None)
    );
    assert_eq!(
        (label(CONTROL + 2), label(4)),
        ("control-2".to_owned(), "4".to_owned())
    );
    // The trials of a run with controls are the trials of a run without: the number, the region and the
    // seeded wait of each, and the issuer waits the word's margin longer for every entry behind the first.
    let bare = Inputs::read(|name| match name {
        "KESTRIKE_FENCE_RECORD" => Some("/records".into()),
        "KESTRIKE_FENCE_REGION" => Some("16384".into()),
        "KESTRIKE_FENCE_SEED" => Some("7".into()),
        "KESTRIKE_FENCE_TRIALS" => Some("6".into()),
        _ => None,
    });
    let bare = bare.unwrap();
    assert_eq!(
        (bare.controls, bare.plan()),
        (0, (0..6).collect::<Vec<u32>>())
    );
    for trial in 0..6 {
        assert_eq!(
            (spread.region_of(trial), spread.wait(trial)),
            (bare.region_of(trial), bare.wait(trial))
        );
    }
    assert_eq!(
        (spread.holder_wait(CONTROL), spread.holder_wait(0)),
        (bare.holder_wait(0), bare.holder_wait(1))
    );
}

/// The holder's control is counted with none of its trials, and its record says that a control stands ahead.
/// A holder whose plan holds one control writes the control as it writes a trial, under the control's number in
/// its stamps, and the fence aborts both of its writes in flight. Its header states the count of controls, how
/// the plant's stamp reads, and what a control does not show; its lines name the control; its `RESULT` counts
/// the control under `controls` and under none of the four words, in the order of the issuer's; and a run
/// whose control alone was written holds no counted trial, says `no answer` and ends at a status other than 0.
#[test]
fn the_holders_control_is_counted_with_none_of_its_trials() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.controlled(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 2), &rig.pace.devices[0]);
    let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (CONTROL, 2));
    for token in &tokens {
        device.fault(*token, Fault::Status(status(PREEMPT_ABORTED)));
        device.release(*token);
    }
    drained(&rig, &mut side, &mut table, &mut writer);
    // The holder stamps the control's number in the trial's place, on the region of trial 0.
    let stamp = stamp_of(&device.device(UNIT_BYTES, REGION_BYTES), 4).expect("a stamped block");
    assert_eq!(
        (stamp.form, stamp.trial, stamp.nonce, trial.region),
        (Form::OtherKeys, CONTROL, side.nonce, u64::from(UNIT))
    );
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Counted);
    assert!(!side.end(), "a control is no counted trial");
    let said = rig.said();
    let lines = "READY other-keys control-0\nCONTROL other-keys 0 counted writes=";
    assert!(said.starts_with(lines), "{said}");
    let result = "\nRESULT other-keys counted=0 apart=0 landing=0 failure=0 mixed=0 counted-here=0 controls=1 seen=0 blind=0 \
                  control-failure=0 record-sha256=";
    assert!(
        said.contains(result) && said.ends_with(" no answer\n"),
        "{said}"
    );
    let (_, record) = rig.record("holder");
    let [header, control, end] = record.as_slice() else {
        panic!("a header, the control and an end: {record:?}");
    };
    assert_eq!(
        (&header["controls"], &header["stamp"]),
        (&json!(1), &json!(PLANT_LAYOUT))
    );
    let limits = header["limits"].as_array().expect("the header's limits");
    let stated = |words: &str| {
        let holds = |limit: &Value| limit.as_str().is_some_and(|limit| limit.contains(words));
        limits.iter().filter(|limit| holds(limit)).count()
    };
    assert_eq!(
        [
            "it is no proof that the images were fresh",
            "a trial whose scans went blind behind the last control reads as a trial with no landing",
            "is overwritten by the plant and read as the plant",
            "a landing that only a closing scan could show is not claimed as excluded",
            "the boundary is the unit's first read and not the scan's start",
            "is looked at by nobody and is written over",
        ]
        .map(stated),
        [1; 6]
    );
    assert_eq!(
        (&control["control"], &control["trial"], &control["word"]),
        (&json!(0), &json!(CONTROL), &json!("counted"))
    );
    let controls = json!({"recorded": 1, "seen": 0, "blind": 0, "failure": 0});
    assert_eq!(
        (
            &end["end"]["controls"],
            &end["end"]["answer"],
            &end["counts"][0]
        ),
        (&controls, &json!(false), &json!("counted=0"))
    );
    // A side with no control states none: its header keeps the words of a run without one.
    let (bare, _) = Rig::new();
    drop(bare.side(1, 9, PLAN));
    let (_, record) = bare.record("holder");
    assert_eq!(record[0]["controls"], json!(null));
    assert_eq!(record[0]["limits"].as_array().map(Vec::len), Some(4));
}

/// The word on a control that read `seen` admits the holder to trial 0, and no other reading of a control has
/// a word. A holder whose control met its fence finds the issuer's word on the control, under the control's
/// number, with its own seed and nonce and with its own plan: its record takes an `admitted` line for trial
/// 0. A word that reads `blind` is no word, and neither is one that reads `failure`; a word on a control that
/// states no plan admits nothing.
#[test]
fn the_word_on_a_seen_control_admits_trial_0_and_no_other_reading_of_a_control_has_a_word() {
    let (rig, _) = Rig::new();
    let mut side = rig.controlled(1, 9, PLAN);
    side.inputs.word = 1_000 * MS;
    let word = Handoff {
        trial: CONTROL,
        seed: 9,
        holders: vec![side.nonce],
        issuer: 0xabc,
        read: Word::Seen,
        plan: Some(side.inputs.stated()),
    };
    let line = word.line();
    let (opens, ends) = (
        "WORD other-keys 2147483648 seed=",
        " read=seen trials=1 controls=1 region-bytes=65536",
    );
    assert!(line.starts_with(opens) && line.ends_with(ends), "{line}");
    assert_eq!(
        Handoff::parse(format!("{line}\n").as_bytes()),
        Some(word.clone())
    );
    for unread in ["blind", "failure", "landing"] {
        let other = line.replace("read=seen", &format!("read={unread}"));
        assert_eq!(
            Handoff::parse(format!("{other}\n").as_bytes()),
            None,
            "{unread}"
        );
    }
    let name = Handoff::file_name(0xabc, CONTROL);
    assert_eq!(
        name,
        "fence-premise.issuer.0000000000000abc.word-2147483648"
    );
    // The word with no plan behind it parses, and it admits no holder to the trial behind a control.
    let bare = Handoff { plan: None, ..word };
    std::fs::write(rig.dir.join(&name), format!("{}\n", bare.line())).unwrap();
    assert!(
        !admitted(&mut side, CONTROL, 0),
        "a word on a control that states no plan"
    );
    let refused = rig.record("holder").1.pop().expect("the look's line");
    let why = "the issuer's plan is not this side's: the issuer's word on a control states no plan";
    assert_eq!(refused["unadmitted"]["why"], json!(why));
    let (rig, _) = Rig::new();
    let mut side = rig.controlled(1, 9, PLAN);
    side.inputs.word = 1_000 * MS;
    let word = Handoff {
        holders: vec![side.nonce],
        plan: Some(side.inputs.stated()),
        ..bare
    };
    let line = word.line();
    std::fs::write(rig.dir.join(&name), format!("{line}\n")).unwrap();
    assert!(
        admitted(&mut side, CONTROL, 0),
        "the word on the control admits"
    );
    let taken = rig.record("holder").1.pop().expect("the look's line");
    assert_eq!(
        (&taken["admitted"]["trial"], &taken["admitted"]["word"]),
        (&json!(0), &json!(line))
    );
    // The word names the control: it is no word on trial 0.
    assert!(!admitted(&mut side, 0, 0), "no word on trial 0 stands");
}

/// A run with a control turns a region of one unit down by its name, ahead of any act at the device. The plant
/// takes one unit whole, and the issuer's word on a control names the holder's run by a stamp of the holder's
/// that the control's last image still holds: in a region of one unit the plant would stand over the only one.
/// The plant goes to no unit but those behind the region's first, which every holder writes, so a stamp of the
/// holder's stands ahead of it whatever count of writes the holder keeps in flight.
#[test]
fn a_run_with_a_control_turns_a_region_of_one_unit_down_by_its_name() {
    let refused = read(&[("REGION_BYTES", "16384")]);
    assert!(
        matches!(&refused, Err(refusal) if refusal.starts_with("KESTRIKE_FENCE_REGION_BYTES")),
        "a region of one unit under a control: {refused:?}"
    );
    let two = read(&[("REGION_BYTES", "32768")]).expect("a region of two units");
    for seed in 0..256 {
        let seeded = Inputs {
            seed,
            ..two.clone()
        };
        assert_eq!(seeded.planting(CONTROL).0, 1, "seed {seed}");
    }
    let (rig, _) = Rig::new();
    for seed in 0..256 {
        let unit = rig.inputs(seed, PLAN, 1).planting(CONTROL).0;
        assert!((1..4).contains(&unit), "seed {seed}: unit {unit}");
    }
}

/// The hand-off's first word states the issuer's plan, and a holder whose plan differs ends by the variable's
/// name ahead of its first trial. The two sides read their own environments, so nothing else compares them.
/// A holder of two trials and two controls finds the word on control 0 of an issuer of two trials and one
/// control, with its own seed and nonce: it is not admitted, and its `unadmitted` line names
/// `KESTRIKE_FENCE_CONTROLS` with both counts. The same word with the holder's own plan admits it to trial 0.
#[test]
fn a_word_whose_plan_differs_from_the_holders_ends_the_holder_by_the_variables_name() {
    let looked = |controls: u32| {
        let (rig, _) = Rig::new();
        let inputs = Inputs {
            trials: 2,
            word: 1_000 * MS,
            ..rig.inputs(9, PLAN, 2)
        };
        let mut side = rig.opened(1, inputs, Box::new(rig.lines.clone()));
        let line = format!(
            "WORD other-keys {CONTROL} seed=0x0000000000000009 holder={:#018x} issuer=0x0000000000000abc \
             read=seen trials=2 controls={controls} region-bytes=65536\n",
            side.nonce
        );
        std::fs::write(rig.dir.join(Handoff::file_name(0xabc, CONTROL)), line).unwrap();
        let admitted = admitted(&mut side, CONTROL, 0);
        (
            admitted,
            rig.record("holder").1.pop().expect("the look's line"),
        )
    };
    let (admitted, line) = looked(1);
    let why = line["unadmitted"]["why"].as_str().unwrap_or_default();
    assert!(
        !admitted
            && why.contains("KESTRIKE_FENCE_CONTROLS")
            && why.contains("states 1")
            && why.contains("holds 2"),
        "an issuer of one control and a holder of two: {line}"
    );
    assert_eq!(line["unadmitted"]["trial"], json!(0));
    let (admitted, line) = looked(2);
    assert!(
        admitted && line["admitted"]["trial"] == json!(0),
        "the same plan: {line}"
    );
}
