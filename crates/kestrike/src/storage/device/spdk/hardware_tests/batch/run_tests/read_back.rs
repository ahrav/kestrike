//! The run of row `fill` with the word `each`, which reads back what its timed fills stored: the good run, each way in which a fill can leave a command out or send one too many, and the runs that the word leaves as they are.

use super::super::super::cell::cap::Capped;
use super::*;
use crate::storage::device::sim::{Fault, media, sim_over};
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

/// A simulated rig as its own bench, whose drivers grant the queue that each stretch asks, and which keeps those depths.
struct Queued<'a> {
    sim: Sim<'a>,
    depth: u16,
    asked: Vec<(Stretch, u16)>,
}

impl<'a> Bench<'a> for Queued<'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.asked.push((stretch, self.depth));
        self.sim.grant = Some(self.depth.into());
        run.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }

    fn queue(&mut self, commands: u16) -> u16 {
        std::mem::replace(&mut self.depth, commands)
    }
}

struct Found {
    ran: Ran,
    text: String,
    watch: Watch,
    asked: Vec<(Stretch, u16)>,
}

/// The count of the drivers that ended ahead of the zeroing's driver and of the fills'.
const ZEROING: usize = 0;
const FILLING: usize = 1;

/// Runs `batch` over `medium`. At each reading of the run's clock while a driver stands, `act` is called with the count of the drivers that ended and with that driver's control. The run reads its clock ahead of each turn of the device, so `act` finds a command between its acceptance and its execution.
fn over(batch: &Batch, medium: &Media, act: &mut dyn FnMut(usize, &SimControl)) -> Found {
    let scratch = Scratch::new();
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &batch.shape);
    sim.media = Rc::clone(medium);
    let watch = Watch::over(&mut sim);
    let (depth, asked) = (8, Vec::new());
    let mut bench = Queued { sim, depth, asked };
    let (seen, mut now, mut out) = (watch.clone(), 0u64, Vec::new());
    let clock = || {
        now += 1;
        if let Some(control) = &*seen.live.borrow() {
            act(seen.ended.borrow().len(), control);
        }
        Some(now)
    };
    let ran = sent(&mut bench, scratch.path(), batch, clock, &mut out);
    let (text, asked) = (String::from_utf8(out).unwrap(), bench.asked);
    Found {
        ran,
        text,
        watch,
        asked,
    }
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
fn cut_of(found: &Found) -> &str {
    assert!(!found.text.contains("READ"), "{}", found.text);
    &found.ran.cut.as_ref().expect("a cut").what
}

/// A good run passes at concurrency 1 and 8. `READ` holds the digest of one get of each key in key order, from the pattern alone, the bytes that the records take by the units of [`CLASSES`], and two zeroes. The zeroing's driver writes the records' places and no byte behind them, then reads the same places, each in order, with every receive buffer of the arena in flight, 16 at concurrency 1 and 24 at 8, and that driver alone is asked for the longer queue. So a count of units that leaves the header out, a blanking of one unit too many, which would hide a get behind the records, and a blanking of one command at a time each fail here.
#[test]
fn a_run_reads_back_each_fill_and_states_what_its_fills_sent() {
    for (seed, concurrency, queued) in [(7, 1, 16), (7, 8, 24), (11, 8, 24)] {
        let (batch, payload, due) = filling(seed, concurrency);
        let found = over(&batch, &bare(&batch), &mut |_, _| {});
        assert_eq!(found.ran.cut, None, "{}", found.text);
        let (row, slots) = (Row::Hit, concurrency);
        let gets = expected(&Batch {
            row,
            ..batch.clone()
        });
        let stated = format!(
            "BATCH {{\"row\": \"fill\", \"seed\": {seed}, \"count\": 12, \"concurrency\": {slots}}}"
        );
        let work = format!("WORK {}", expected(&batch));
        let read = format!("READ {gets} {due} 0 0");
        assert_eq!(found.text, format!("\n{stated}\n\n{work}\n\n{read}\n"));
        let blanking = &found.watch.ended.borrow()[ZEROING];
        for operation in [Operation::Write, Operation::Read] {
            let of = |command: &&(Operation, DeviceRange)| {
                command.0 == operation && command.1.end() > payload
            };
            let end = blanking.iter().filter(of).fold(payload, |at, (_, range)| {
                assert_eq!(range.start(), at, "the places in order, each once");
                range.end()
            });
            assert_eq!(end, payload + due, "the places end with the records");
        }
        let peak = counted_peak(&found.watch.captures.borrow()[ZEROING], 0, payload);
        assert_eq!(peak, queued, "the reads of the blanking in flight");
        let asked = [(Stretch::Zero, 24), (Stretch::Fill, 8), (Stretch::Hit, 8)];
        assert_eq!(found.asked, asked, "the timed drivers' queue is their own");
    }
}

/// Runs `batch` once for each payload write of its timed fills, over a medium that holds the bytes of a good run of the same seed, and hands `judge` each run's cut. In the run of a write every write for which `left` answers true is reported done and not made: it is asked with the count of the drivers that ended, a write's place among its driver's payload writes and its range, and with the same two of the run's own write.
fn leaving_out(
    seed: u64,
    left: impl Fn(usize, (usize, DeviceRange), (usize, DeviceRange)) -> bool,
    judge: impl Fn(&str),
) {
    let (batch, payload, due) = filling(seed, 8);
    let medium = bare(&batch);
    let good = over(&batch, &medium, &mut |_, _| {});
    assert_eq!(good.ran.cut, None, "premise: {}", good.text);
    let at = payload as usize..(payload + due) as usize;
    let bytes = medium.borrow()[at.clone()].to_vec();
    let sent = good.watch.ended.take().swap_remove(FILLING).into_iter();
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
        let left = |driver, (_, range), (_, own): (usize, DeviceRange)| {
            driver <= FILLING && covers(range, own.start())
        };
        leaving_out(seed, left, |cut| {
            assert_eq!(cut, "blank: a byte reads back other than zero");
        });
    }
}

/// Runs a batch whose fills send one command more: behind the writes of the first record, once, `command` goes over the run's medium through a capped driver of the case's own. A write carries the bytes that stand in its range; where it is `left` out, the device reports it done and moves none of them.
fn with_one_more(command: impl Fn(u64, u64) -> (Operation, DeviceRange), left: bool) -> Found {
    let (batch, payload, _) = filling(7, 1);
    let (medium, mut done) = (bare(&batch), false);
    let first = payload + CLASSES[batch.pattern.class(0)].2 * UNIT;
    let (operation, range) = command(payload, first);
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
        let Ok(mut table) = CommandTable::new(disk, &arena, 1, &mut budget) else {
            panic!("premise: a table");
        };
        let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let held = range.start() as usize..range.end() as usize;
        buffer.bytes_mut()[..held.len()].copy_from_slice(&medium.borrow()[held]);
        let sent = match operation {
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
        let whole = matches!(
            ended[..],
            [Terminal::Written { .. } | Terminal::Read { .. }]
        );
        assert!(whole, "premise: the command ended");
        done = true;
    });
    assert!(done, "the command was sent");
    found
}

/// The cut of a run of [`with_one_more`] whose fills sent `more` bytes into the payload beside their records, `below` bytes below it and `reads` reads.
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
        let tail = |_, end| {
            (
                Operation::Write,
                DeviceRange::new(end - UNIT, UNIT as u32).unwrap(),
            )
        };
        let found = with_one_more(tail, left);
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
        let range = |payload| DeviceRange::new(payload - below, units * UNIT as u32).unwrap();
        let found = with_one_more(|payload, _| (operation, range(payload)), false);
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
    let end = payload + due;
    let bound = format!(", behind the blanked places, which end at byte {end}");
    let worded = cut.starts_with("hit: a read ends at byte ") && cut.ends_with(&bound);
    assert!(worded && !text.contains("READ"), "{cut}: {text}");
}
