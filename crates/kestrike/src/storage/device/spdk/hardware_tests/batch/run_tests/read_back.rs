//! The run of row `fill` with the word `each`, which reads back what its timed fills stored: the good run, each way in which a fill can leave a command out or send one too many, and the runs that the word leaves as they are.

use super::super::super::cell::{cap::Capped, shape::Record};
use super::super::{judged, judged_tests};
use super::*;
use crate::storage::device::sim::{Fault, Stage, media, sim_over};
use crate::storage::volume_fixture::config_for;
use crate::storage::{CommandTable, CommandToken, DeviceStatus, EngineBudget, PoolKind, Terminal};

/// The four classes of the io2 workload file, each with its metadata's bytes, its body's bytes and the units of 4096 bytes that its record takes, worked by hand. A record is a header, the metadata and the body, filled up to a whole unit. Its header is 108 bytes, 4 bytes for each window of 8192 bytes that the metadata and the body need, and 4 more. 120 + 48 + 8192 = 8360 bytes end in the third unit, 120 + 48 + 15743 = 15911 in the fourth and 232 + 48 + 241011 = 241291 in the 59th; 116 + 8076 = 8192 fill two units to the byte.
const CLASSES: [(usize, usize, u64); 4] = [
    (48, 8192, 3),
    (48, 15743, 4),
    (48, 241011, 59),
    (0, 8076, 2),
];
const UNIT: u64 = 4096;
const FILLS: u64 = 12;

/// The pattern of `seed` over `keys` keys of the four classes at equal weights.
fn pattern(seed: u64, keys: u64) -> Pattern {
    let classes = CLASSES.map(|(metadata, body, _)| Class { metadata, body });
    Pattern::new(seed, keys, classes.to_vec(), &[1; 4]).unwrap()
}

/// A batch of row `fill` with the word `each`, whose keys hold each of the four classes, with the first payload byte of its volume and the bytes that its records take there by [`CLASSES`].
fn filling(seed: u64, concurrency: u32) -> (Batch, u64, u64) {
    let mut batch = batch(Row::Fill, seed, (FILLS, 0), concurrency);
    (batch.pattern, batch.hits) = (pattern(seed, FILLS), Hits::Each);
    batch.shape.classes = batch.pattern.classes().to_vec();
    let held = |class| (0..FILLS).any(|key| batch.pattern.class(key) == class);
    assert!((0..4).all(held), "premise: seed {seed} draws each class");
    let units = (0..FILLS).map(|key| CLASSES[batch.pattern.class(key)].2);
    let (payload, due) = (batch.shape.prefix().unwrap(), units.sum::<u64>() * UNIT);
    (batch, payload, due)
}

/// The count of the drivers that ended ahead of the zeroing's driver and of the fills'.
const ZEROING: usize = 0;
const FILLING: usize = 1;

/// Runs `batch` over `medium`, with `turned` as the hook of [`Acts`] at each reading of the run's clock.
fn over(batch: &Batch, medium: &Media, turned: Turned<'_>) -> Watched {
    let scratch = Scratch::new();
    let acts = Acts {
        medium: Some(Rc::clone(medium)),
        turned: Some(turned),
        ..Acts::default()
    };
    acted(batch, scratch.path(), acts)
}

/// A medium for a run of `batch`, with no byte written.
fn bare(batch: &Batch) -> Media {
    media(batch.shape.bytes + UNIT)
}

/// The writes that the driver of `control` accepted at or past the device byte `from`, in their order.
fn writes(control: &SimControl, from: u64) -> Vec<(CommandToken, DeviceRange)> {
    let write = |event: Captured| match event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } if device.start() >= from => Some((token, device)),
        _ => None,
    };
    let events = control.capture().events.into_iter();
    events.filter_map(write).collect()
}

/// The device reports the write done and moves no byte of it.
const LEFT_OUT: Fault = Fault::Status(DeviceStatus::Nvme(0));

/// The cut of a run that ended with no `READ`.
fn cut_of(found: &Watched) -> &str {
    assert!(!found.text.contains("READ"), "{}", found.text);
    &found.ran.cut.as_ref().expect("a cut").what
}

/// A good run passes at concurrency 1 and 8. `READ` holds the digest of one get of each key in key order, from the pattern alone, the bytes that the records take by the units of [`CLASSES`], and two zeroes, and the checker reads the run's record ok. So a count of units that gives each record the largest class's header, which takes the last class into a third unit, fails here.
#[test]
fn a_run_reads_back_each_fill_and_states_what_its_fills_sent() {
    for (seed, concurrency, depth) in [(7, 1, 16), (7, 8, 22), (11, 8, 22)] {
        let (batch, _, due) = filling(seed, concurrency);
        let Watched { ran, text, .. } = over(&batch, &bare(&batch), &mut |_, _| {});
        assert_eq!(ran.cut, None, "{text}");
        let mut gets = batch.clone();
        gets.row = Row::Hit;
        let lines = [
            format!("BLANK {depth}"),
            format!(
                "BATCH {{\"row\": \"fill\", \"seed\": {seed}, \"count\": 12, \"concurrency\": {concurrency}}}"
            ),
            format!("WORK {}", expected(&batch)),
            format!("READ {} {due} 0 0", expected(&gets)),
        ];
        let printed = lines.each_ref().map(|line| format!("\n{line}\n"));
        assert_eq!(text, printed.concat());
        let mut given = judged_tests::given(Row::Fill, Path::new("/var/lib/kestrike/batch"));
        given.batch = batch;
        let (opens, lines) = ((&ran.opens[0], &ran.opens[1]), lines.each_ref());
        let line = record::line_read_back(&given, opens, lines.map(String::as_str), false);
        let result = judged::result(&record::read(&line).unwrap());
        let read = (&result["ok"], &result["open"]);
        assert_eq!(read, (&true.into(), &"cold".into()));
    }
}

/// The blanking writes the records' places and then reads them, each in order, once and to their last byte, and no byte behind them: one unit too many would hide a get behind the records. It holds every free receive buffer of the arena in flight, 16 at concurrency 1, or as many commands as the driver grants, less the two that its reservation limits keep, 22 of 24 at concurrency 8 and 8 of 8 over a driver that states no such limits, and states that depth. The device ends one command a turn here. Every command of the zeroing's driver has ended when that driver does, and `BATCH` stands behind that end. The drivers of the two opens are asked for the queue they had. So a blanking of one command at a time, one that leaves its last commands open, and a longer queue that stays for the timed fills each fail here.
#[test]
fn the_blanking_covers_the_records_places_with_a_queue_and_ends_ahead_of_the_fills() {
    for (concurrency, depth) in [(1, 16), (8, 22)] {
        let (batch, payload, due) = filling(7, concurrency);
        let mut held = Vec::new();
        let found = over(&batch, &bare(&batch), &mut |driver, control| {
            if driver == ZEROING {
                held.drain(..).for_each(|token| control.release(token));
                held.extend(control.ready(Stage::Execute).into_iter().skip(1));
                held.iter().for_each(|&token| control.hold(token));
            }
        });
        for operation in [Operation::Write, Operation::Read] {
            let mut at = payload;
            for (held, range) in &found.sessions[ZEROING] {
                if *held == operation && range.end() > payload {
                    assert_eq!(range.start(), at, "{operation:?}: in order, each once");
                    at = range.end();
                }
            }
            assert_eq!(at, payload + due, "{operation:?}: to the records' end");
        }
        let events = &found.captures[ZEROING];
        assert_eq!(counted_peak(events, 0, payload), depth, "in flight");
        let ended = (events.iter()).filter(|event| matches!(event, Captured::Delivered { .. }));
        assert_eq!(2 * ended.count(), events.len(), "none open at its end");
        assert_eq!(found.places[1].0, FILLING, "BATCH behind that end");
        assert_eq!(found.queues, [24, 8, 8].map(Some), "the zeroing's alone");
    }
    let text = ran(&filling(7, 8).0).1;
    assert!(text.starts_with("\nBLANK 8\n"), "a grant of 8: {text}");
}

/// A driver that takes reservation commands keeps slots of its table for them, as the driver of a volume does. Of the 24 slots that this one grants it keeps 2, and a run over it is whole. A blanking that sends a command for each slot is refused at the 23rd and ends every run. A shape record that asks 40 slots gets them for the blanking too, which then has each of the arena's 24 receive buffers in flight.
#[test]
fn the_blanking_leaves_the_slots_that_the_driver_keeps_for_its_reservation_commands() {
    let wide = EBS.replace(":16,", ":40,");
    for (record, queue, depth) in [(None, 24, 22), (Some(wide), 40, 24)] {
        let (mut batch, ..) = filling(7, 8);
        batch.shape.record = record.map(|record| Record::parse(record.as_bytes()).unwrap());
        let Watched { ran, queues, .. } = over(&batch, &bare(&batch), &mut |_, _| {});
        assert_eq!((ran.cut, queues[ZEROING]), (None, Some(queue)));
        assert_eq!(ran.lines[0], format!("BLANK {depth}"));
    }
}

/// A run with the word is refused ahead of any act where the last unit of a class's record could be written and blank: a body of 16265 bytes with no metadata leaves one byte there behind a header of 120, one of 16286 bytes 22, and one of 16287 the 23 that hold two whole words of the body.
#[test]
fn a_class_whose_last_unit_could_be_blank_is_refused_by_name_ahead_of_any_act() {
    let short = "class 1: fewer than 23 bytes of the body in the record's last unit";
    for (body, cut) in [(16_265, short), (16_286, short), (16_287, "called")] {
        let (mut batch, ..) = filling(7, 8);
        batch.shape.classes[1] = Class { metadata: 0, body };
        batch.pattern = Pattern::new(7, FILLS, batch.shape.classes.clone(), &[1; 4]).unwrap();
        let (scratch, mut bench) = (Scratch::new(), Noting::default());
        let (dir, mut out) = (scratch.path(), Vec::new());
        let ran = sent(&mut bench, dir, &batch, ticking(), &mut out);
        assert_eq!(ran.cut, Some(Cut::new(cut)), "{body}");
        assert_eq!(bench.0.is_empty(), cut == short, "{body}: {:?}", bench.0);
    }
}

/// A payload write of a driver: its place among them, and its range.
type Write = (usize, DeviceRange);

/// Runs `batch` once for each payload write of its timed fills, over a medium that holds the bytes of a good run of the same seed, and hands `judge` each run's cut. In the run of a write every write for which `left` answers true is reported done and not made: it is asked with the count of the drivers that ended, a write's place among its driver's payload writes and its range, and with the same two of the run's own write.
fn leaving_out(seed: u64, left: impl Fn(usize, Write, Write) -> bool, judge: impl Fn(&str)) {
    let (batch, payload, due) = filling(seed, 8);
    let medium = bare(&batch);
    let good = over(&batch, &medium, &mut |_, _| {});
    assert_eq!(good.ran.cut, None, "premise: {}", good.text);
    let at = payload as usize..(payload + due) as usize;
    let bytes = medium.borrow()[at.clone()].to_vec();
    let sent = good.sessions.into_iter().nth(FILLING).unwrap().into_iter();
    let sent = sent.filter(|(_, range)| range.start() >= payload);
    for own in sent.map(|(_, range)| range).enumerate() {
        medium.borrow_mut()[at.clone()].copy_from_slice(&bytes);
        let mut out = Vec::new();
        let found = over(&batch, &medium, &mut |driver, control| {
            for (nth, (write, range)) in writes(control, payload).into_iter().enumerate() {
                if left(driver, (nth, range), own) && !out.contains(&(driver, nth)) {
                    control.fault(write, LEFT_OUT);
                    out.push((driver, nth));
                }
            }
        });
        assert!(!out.is_empty(), "seed {seed}: {own:?} was left out");
        judge(cut_of(&found));
    }
}

/// Each payload write of the timed fills, left out once over the same seed's bytes, ends the run at a get of the read-back. A run that blanks nothing finds the older run's equal bytes there and passes most of them.
#[test]
fn each_write_of_the_timed_fills_left_out_over_equal_bytes_ends_the_run() {
    for seed in [7, 11] {
        let left = |driver, (nth, _), (own, _)| driver == FILLING && nth == own;
        leaving_out(seed, left, |cut| {
            assert!(cut.starts_with("hit: get of key "), "{cut}");
        });
    }
}

/// Every write at one place left out, the zero with the fill, ends the run ahead of its fills: the older run's byte stands there, and the blanking reads it. A blanking that is not read back passes, since the get finds that older byte right.
#[test]
fn every_write_at_one_place_left_out_the_zero_with_the_fill_ends_the_run() {
    for seed in [7, 11] {
        let covers = |range: DeviceRange, byte| (range.start()..range.end()).contains(&byte);
        let left = |driver, (_, range): Write, (_, own): Write| {
            driver <= FILLING && covers(range, own.start())
        };
        leaving_out(seed, left, |cut| {
            assert_eq!(cut, "blank: a byte is not zero");
        });
    }
}

/// Runs a batch whose fills send one command more: behind the writes of the first record, once, the operation `of` over `units` units goes over the run's medium through a capped driver of the case's own, from the device byte that `at` gives for the payload's first byte and the first record's end. A write carries the bytes that stand in its range; where it is `left` out, the device reports it done and moves none of them.
fn one_more((of, units): (Operation, u64), at: impl Fn(u64, u64) -> u64, left: bool) -> Watched {
    let (batch, payload, _) = filling(7, 1);
    let (medium, mut done) = (bare(&batch), false);
    let first = payload + CLASSES[batch.pattern.class(0)].2 * UNIT;
    let (start, len) = (at(payload, first), units * UNIT);
    let range = DeviceRange::new(start, len as u32).unwrap();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let found = over(&batch, &medium, &mut |driver, control| {
        // At one fill in flight, a write behind the first record's place follows the end of that record's writes.
        if driver != FILLING || done || writes(control, first).is_empty() {
            return;
        }
        let (mut config, mut budget) = (config_for(7), EngineBudget::new(usize::MAX));
        config.capacity = batch.shape.bytes;
        let (disk, control) = sim_over(config, Rc::clone(&medium));
        let disk = Capped::new(disk, batch.shape.bytes).unwrap();
        let mut table = CommandTable::new(disk, &arena, 1, &mut budget).unwrap();
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let held = start as usize..(start + len) as usize;
        buffer.bytes_mut()[..held.len()].copy_from_slice(&medium.borrow()[held]);
        let sent = match of {
            Operation::Write => table.submit_write(buffer, range),
            Operation::Read => table.submit_read(buffer, range),
        };
        let token = sent.unwrap_or_else(|rejected| panic!("{:?}", rejected.refusal));
        if left {
            control.fault(token, LEFT_OUT);
        }
        control.tick(1);
        let mut ended = Vec::with_capacity(1);
        table.poll(&mut ended);
        let failed = matches!(ended[..], [] | [Terminal::Failed { .. }]);
        assert!(!failed, "premise: the command ended");
        done = true;
    });
    assert!(done, "the command was sent");
    found
}

/// The cut of a run of [`one_more`] whose fills sent `more` bytes into the payload beside their records, `below` bytes below it and `reads` reads.
fn sent_beside(more: u64, below: u64, reads: u64) -> String {
    let (.., due) = filling(7, 1);
    let payload = due + more;
    format!(
        "fill: {payload} bytes written into the payload, {below} below it and {reads} reads, where the records take {due} bytes"
    )
}

/// A tree that writes the tail of a record a second time ends the run, with that second write in place and with it left out. A check that reads bytes alone passes both, the second of them over a write that reached no device.
#[test]
fn the_tail_of_a_record_written_twice_ends_the_run_in_place_and_left_out() {
    for left in [false, true] {
        let found = one_more((Operation::Write, 1), |_, end| end - UNIT, left);
        assert_eq!(cut_of(&found), sent_beside(UNIT, 0, 0), "left out: {left}");
    }
}

/// A write below the payload and a read, each sent once between `BATCH` and `WORK`, end the run. A write that lies across the payload's start counts on both sides of it. A run that holds the payload's bytes alone passes the first two.
#[test]
fn a_write_below_the_payload_and_a_read_among_the_timed_fills_each_end_the_run() {
    for (operation, below, units, cut) in [
        (Operation::Write, UNIT, 1, sent_beside(0, UNIT, 0)),
        (Operation::Read, 0, 1, sent_beside(0, 0, 1)),
        (Operation::Write, UNIT, 2, sent_beside(UNIT, UNIT, 0)),
    ] {
        let found = one_more((operation, units), |payload, _| payload - below, false);
        assert_eq!(cut_of(&found), cut, "{operation:?} of {units} units");
    }
}

/// A get whose record lies behind the blanked places ends the run. Behind the clean stop of the timed fills the case removes the owner file, and a cold tenure of its own fills a further key and then the run's keys with the same bytes and stops cleanly, so each record lies one record further on. Every get of the read-back is then a hit with its key's bytes, and a run that holds no bound on its reads prints `READ`.
#[test]
fn a_get_whose_record_lies_behind_the_blanked_places_ends_the_run() {
    let (batch, payload, due) = filling(7, 8);
    let scratch = Scratch::new();
    let (dir, classes) = (scratch.path(), batch.shape.classes.as_slice());
    let mut further = |sim: &mut Sim<'_>| {
        std::fs::remove_file(dir.join(state::OWNER)).unwrap();
        let (storages, mut admit) = (Storages::default(), || Ok(()));
        let (_, tenure) = open(sim, dir, &batch.shape, &storages, &mut admit);
        let mut tenure = tenure.expect("premise: a cold tenure");
        let mut rows = fills(&pattern(7, FILLS + 1), FILLS + 1).unwrap();
        rows.rotate_right(1);
        let bounds = Bounds {
            concurrency: NonZeroUsize::MIN,
            cut_us: u64::MAX,
            cut: "limit",
            phase: "further",
            filling: true,
            ends: Ends::AtPoll,
        };
        let mut ops = Local::new(sim, &mut tenure, 7, classes).unwrap();
        let mut take = |sample: Sample| served("further", &sample);
        let (mut clock, rows) = (ticking(), (rows.as_slice(), classes));
        let filled = timed::run(&mut ops, &mut clock, rows, Mode::Closed, bounds, &mut take);
        assert!(filled.is_ok(), "premise: the further tenure's fills");
        drop(ops);
        clean_stop(sim, tenure, &mut admit).expect("premise: a clean stop");
    };
    let Watched { ran, text, .. } = watched(&batch, dir, &mut further);
    let cut = ran.cut.expect("a cut").what;
    let bound = format!(
        ", behind the blanked places, which end at byte {}",
        payload + due
    );
    let worded = cut.starts_with("hit: a read ends at byte ") && cut.ends_with(&bound);
    assert!(worded && !text.contains("READ"), "{cut}: {text}");
}

/// A run of row `fill` with a count, and a run of row `hit` with a count and with the word, print and record over 24 fills at seed 7 the bytes of the stored file, which three runs left that read no fill back; `VERSION` stands there in the place of the open's format version. So a run that reads back or prints `READ` for any of the three, and a record that gains a member, fail here.
#[test]
fn the_runs_that_read_no_fill_back_print_and_record_the_stored_bytes() {
    let (version, mut text) = (crate::storage::recovery::BLOCK_VERSION, String::new());
    let (drawn, each) = (Hits::Drawn(64), Hits::Each);
    for (row, hits) in [(Row::Fill, drawn), (Row::Hit, drawn), (Row::Hit, each)] {
        let mut given = judged_tests::given(row, Path::new("/var/lib/kestrike/batch"));
        given.batch.hits = hits;
        let (ran, printed) = ran(&given.batch);
        assert_eq!(ran.cut, None, "{row:?} {hits:?}: {printed}");
        let (open, lines) = (ran.opens.last().unwrap(), (&*ran.lines[0], &*ran.lines[1]));
        text += &(printed + &record::line(&given, open, lines, false));
    }
    let stored = include_str!("stored-runs.txt");
    assert_eq!(text, stored.replace("VERSION", &version.to_string()));
}
