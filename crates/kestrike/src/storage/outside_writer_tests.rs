use super::outside_arm::{Arm, Command, FlushCost, SPAN, Terms, quantile};
use super::seeded::SplitMix64;

const MIB: u32 = 1 << 20;
const READ: u32 = 16_384;
const SUBMIT_MIB_US: f64 = 146.0;
const SUBMIT_READ_US: f64 = 10.0;

/// Each row lists the job name, reader queue depth, writes per sync (0 disables syncing), and the disk's
/// reads a second, writes a second and read p99 in ms.
const SET: [(&str, usize, u64, f64, f64, f64); 8] = [
    ("rw-n-qd001", 1, 0, 2.9, 257.8, 2_432.7),
    ("rw-n-qd004", 4, 0, 13.3, 250.9, 2_432.7),
    ("rw-n-qd008", 8, 0, 27.5, 241.2, 2_432.7),
    ("rw-s262-qd001", 1, 262, 2.8, 253.1, 1_132.46),
    ("rw-s262-qd004", 4, 262, 20.1, 238.6, 1_132.46),
    ("rw-s262-qd008", 8, 262, 51.9, 215.0, 1_132.46),
    ("rw-s001-qd001", 1, 1, 51.4, 50.1, 181.4),
    ("rw-s001-qd004", 4, 1, 128.3, 31.0, 175.11),
];

#[derive(Debug, Clone, Copy)]
struct Job {
    readers: usize,
    fsync: u64,
    /// A command that has waited `age_us` is served first; 0 turns the bound off.
    age_us: f64,
    seconds: f64,
    seed: u64,
}

#[derive(Debug, Clone, Default)]
struct Played {
    reads: f64,
    writes: f64,
    read_p50_ms: f64,
    read_p99_ms: f64,
    write_p50_ms: f64,
    sync_p50_ms: f64,
    read_positionings: f64,
    write_positionings: f64,
}

#[derive(Debug, Clone, Copy)]
struct Sent {
    arrive_us: f64,
    issued_us: f64,
    command: Command,
    reader: Option<usize>,
}

fn full_form(flush: FlushCost) -> Terms {
    Terms {
        linger_us: 25.0,
        skip: 65_536.0,
        segments: 1,
        flush,
        ..Terms::write_cached()
    }
}

fn play(terms: Terms, job: Job) -> Played {
    let mut arm = Arm::new(terms, 1.0);
    let mut rng = SplitMix64::new(job.seed);
    let places = SPAN as u64 / u64::from(READ);
    let mut read = |issued_us: f64, reader: usize| Sent {
        arrive_us: issued_us + terms.behind_us,
        issued_us,
        command: Command {
            start: (rng.next_u64() % places) * u64::from(READ),
            bytes: READ,
            write: false,
        },
        reader: Some(reader),
    };
    let write = |issued_us: f64, at: u64| Sent {
        arrive_us: issued_us + terms.behind_us,
        issued_us,
        command: Command {
            start: at * u64::from(MIB),
            bytes: MIB,
            write: true,
        },
        reader: None,
    };
    let mut sent: Vec<Sent> = (0..job.readers)
        .map(|reader| read(SUBMIT_READ_US, reader))
        .collect();
    sent.push(write(SUBMIT_MIB_US, 0));
    let (mut written, mut hold_us) = (0u64, 0.0f64);
    let (mut read_waits, mut write_waits, mut sync_waits) = (Vec::new(), Vec::new(), Vec::new());
    let (mut read_moves, mut write_moves) = (0u64, 0u64);
    let end_us = job.seconds * 1e6;
    loop {
        let first = (sent.iter().map(|one| one.arrive_us)).fold(f64::INFINITY, f64::min);
        let now = arm.leaves(0.0).max(hold_us).max(first);
        if now > end_us {
            break;
        }
        let mut arrived: Vec<usize> = (0..sent.len())
            .filter(|&at| sent[at].arrive_us <= now)
            .collect();
        arrived.sort_by(|&a, &b| sent[a].arrive_us.total_cmp(&sent[b].arrive_us));
        arrived.truncate(terms.held);
        let aged = (job.age_us > 0.0 && now - sent[arrived[0]].arrive_us >= job.age_us)
            .then_some(arrived[0]);
        let nearest = arrived.iter().copied().min_by(|&a, &b| {
            let cost = |at: usize| arm.positioning(now, sent[at].command.start);
            cost(a).total_cmp(&cost(b))
        });
        let chosen = sent.swap_remove(aged.or(nearest).expect("a command that arrived"));
        let (done, positioned) = arm.serve(now, chosen.command);
        match chosen.reader {
            Some(reader) => {
                read_waits.push(done - chosen.issued_us);
                read_moves += u64::from(positioned);
                sent.push(read(done + SUBMIT_READ_US, reader));
            }
            None => {
                write_waits.push(done - chosen.issued_us);
                write_moves += u64::from(positioned);
                written += 1;
                let mut next = done;
                if job.fsync > 0 && written % job.fsync == 0 {
                    hold_us = arm.flush(done + terms.behind_us);
                    sync_waits.push(hold_us - done);
                    next = hold_us;
                }
                sent.push(write(next + SUBMIT_MIB_US, written));
            }
        }
    }
    let (reads, writes) = (read_waits.len() as f64, write_waits.len() as f64);
    Played {
        reads: reads / job.seconds,
        writes: writes / job.seconds,
        read_p50_ms: quantile(&mut read_waits, 0.5) / 1e3,
        read_p99_ms: quantile(&mut read_waits, 0.99) / 1e3,
        write_p50_ms: quantile(&mut write_waits, 0.5) / 1e3,
        sync_p50_ms: quantile(&mut sync_waits, 0.5) / 1e3,
        read_positionings: read_moves as f64 / reads.max(1.0),
        write_positionings: write_moves as f64 / writes.max(1.0),
    }
}

#[test]
fn outside_probe_prints_the_reads_beside_a_writer_under_each_form() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    let ages = [0.0, 2_432_700.0];
    let forms = [("sets", FlushCost::Sets), ("drain", FlushCost::Drain)];
    for (form, flush) in forms {
        for age_us in ages {
            for (name, readers, fsync, set_reads, set_writes, set_p99) in SET {
                for seed in 1..=3 {
                    let job = Job {
                        readers,
                        fsync,
                        age_us,
                        seconds: 60.0,
                        seed,
                    };
                    let read = play(full_form(flush), job);
                    println!(
                        "WRITER job={name} form={form} age_ms={:.1} seed={seed} reads={:.1} set_reads={set_reads} writes={:.1} set_writes={set_writes} read_p50_ms={:.2} read_p99_ms={:.1} set_read_p99={set_p99} write_p50_ms={:.2} sync_p50_ms={:.2} read_positionings={:.3} write_positionings={:.3}",
                        age_us / 1e3,
                        read.reads,
                        read.writes,
                        read.read_p50_ms,
                        read.read_p99_ms,
                        read.write_p50_ms,
                        read.sync_p50_ms,
                        read.read_positionings,
                        read.write_positionings,
                    );
                }
            }
        }
    }
}

/// Eight slots in a closed loop; each slot issues a 16 KiB read with probability 0.95 and a 1 MiB write
/// otherwise, both at scattered places.
fn mix(terms: Terms, seconds: f64, seed: u64) -> Played {
    let mut arm = Arm::new(terms, 1.0);
    let mut rng = SplitMix64::new(seed);
    let mut draw = |issued_us: f64, slot: usize| {
        let write = rng.next_u64() % 100 >= 95;
        let bytes = if write { MIB } else { READ };
        let places = SPAN as u64 / u64::from(bytes) - 1;
        Sent {
            arrive_us: issued_us + terms.behind_us,
            issued_us,
            command: Command {
                start: (rng.next_u64() % places) * u64::from(bytes),
                bytes,
                write,
            },
            reader: Some(slot),
        }
    };
    let mut sent: Vec<Sent> = (0..8).map(|slot| draw(SUBMIT_READ_US, slot)).collect();
    let (mut read_waits, mut write_waits) = (Vec::new(), Vec::new());
    let end_us = seconds * 1e6;
    loop {
        let first = (sent.iter().map(|one| one.arrive_us)).fold(f64::INFINITY, f64::min);
        let now = arm.leaves(0.0).max(first);
        if now > end_us {
            break;
        }
        let nearest = (0..sent.len())
            .filter(|&at| sent[at].arrive_us <= now)
            .min_by(|&a, &b| {
                let cost = |at: usize| arm.positioning(now, sent[at].command.start);
                cost(a).total_cmp(&cost(b))
            });
        let chosen = sent.swap_remove(nearest.expect("a command that arrived"));
        let (done, _) = arm.serve(now, chosen.command);
        let slot = chosen.reader.expect("a slot");
        if chosen.command.write {
            write_waits.push(done - chosen.issued_us);
            sent.push(draw(done + SUBMIT_MIB_US, slot));
        } else {
            read_waits.push(done - chosen.issued_us);
            sent.push(draw(done + SUBMIT_READ_US, slot));
        }
    }
    Played {
        reads: read_waits.len() as f64 / seconds,
        writes: write_waits.len() as f64 / seconds,
        read_p50_ms: quantile(&mut read_waits, 0.5) / 1e3,
        read_p99_ms: quantile(&mut read_waits, 0.99) / 1e3,
        write_p50_ms: quantile(&mut write_waits, 0.5) / 1e3,
        ..Played::default()
    }
}

#[test]
fn outside_probe_prints_the_mix_under_the_form() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    for seed in 1..=3 {
        let read = mix(full_form(FlushCost::Sets), 60.0, seed);
        println!(
            "WRITER job=mix-r95-qd008 seed={seed} reads={:.1} set_reads=342.6 writes={:.1} set_writes=18.6 read_p50_ms={:.2} set_read_p50=15.14 read_p99_ms={:.1} set_read_p99=110.62 write_p50_ms={:.2} set_write_p50=3.23",
            read.reads, read.writes, read.read_p50_ms, read.read_p99_ms, read.write_p50_ms,
        );
    }
}

fn job(readers: usize, fsync: u64, age_us: f64) -> Job {
    Job {
        readers,
        fsync,
        age_us,
        seconds: 20.0,
        seed: 7,
    }
}

#[test]
fn a_writer_that_no_sync_holds_keeps_the_arm_and_a_sync_behind_each_write_gives_each_reader_a_read()
{
    let terms = full_form(FlushCost::Sets);
    let alone = play(terms, job(4, 0, 0.0));
    assert!(alone.reads < 1.0, "{alone:?}");
    assert!(alone.writes > 240.0, "{alone:?}");
    assert!(alone.write_positionings < 0.01, "{alone:?}");
    let aged = play(terms, job(1, 0, 2_432_700.0));
    assert!((0.3..0.5).contains(&aged.reads), "{aged:?}");
    assert!(aged.read_p99_ms > 2_400.0, "{aged:?}");
    let each = play(terms, job(1, 1, 0.0));
    assert!(each.reads > 30.0, "{each:?}");
    assert!((each.reads / each.writes - 1.0).abs() < 0.05, "{each:?}");
    assert!(each.write_positionings > 0.95, "{each:?}");
    let four = play(terms, job(4, 1, 0.0));
    assert!((3.5..5.5).contains(&(four.reads / four.writes)), "{four:?}");
    let second = play(terms, job(4, 262, 0.0));
    assert!(
        second.reads > 3.0 * alone.reads.max(0.5),
        "{second:?} {alone:?}"
    );
    assert!(second.reads < 10.0, "{second:?}");
}
