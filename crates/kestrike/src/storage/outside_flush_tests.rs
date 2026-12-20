use std::collections::VecDeque;

use super::outside_arm::{
    Arm, Command, FLUSH_SET, Flight, FlushCost, Terms, flush_set_us, in_sequence, job, quantile,
};

const MIB: u32 = 1 << 20;
const SUBMIT_MIB_US: f64 = 146.0;

const WRITE_SET: [(usize, f64, f64, f64, f64); 6] = [
    (1, 262.03, 3.65, 4.15, 4.69),
    (2, 231.72, 4.11, 6.39, 79.17),
    (4, 235.67, 8.09, 47.45, 129.5),
    (8, 261.49, 29.49, 33.82, 38.01),
    (16, 259.84, 59.51, 68.68, 89.65),
    (32, 261.24, 120.06, 135.27, 145.75),
];

const PLACE_SET: [(u64, f64, f64, f64); 5] = [
    (1, 82.71, 371.2, 387.97),
    (4, 162.22, 187.7, 214.96),
    (8, 179.16, 170.92, 208.67),
    (32, 229.26, 130.55, 173.02),
    (83, 244.1, 114.82, 246.42),
];

#[derive(Debug, Clone, Copy)]
struct Fio {
    depth: usize,
    fsync: u64,
    bytes: u32,
    writes: u64,
    submit_us: f64,
}

#[derive(Debug, Clone, Copy)]
struct Played {
    a_second: f64,
    p50_ms: f64,
    p90_ms: f64,
    p99_ms: f64,
    flush_ms: f64,
    standing: f64,
    beyond_ms: f64,
}

fn submit_us(bytes: u32) -> f64 {
    10.0 + (SUBMIT_MIB_US - 10.0) * f64::from(bytes) / f64::from(MIB)
}

fn sequence(depth: usize, fsync: u64) -> Fio {
    Fio {
        depth,
        fsync,
        bytes: MIB,
        writes: 21_248,
        submit_us: submit_us(MIB),
    }
}

fn play(terms: Terms, job: Fio) -> Played {
    let mut arm = Arm::new(terms, 1.0);
    let mut out: VecDeque<(f64, f64)> = VecDeque::new();
    let (mut now, mut waits) = (0.0f64, Vec::new());
    let (mut flushes, mut flush_us, mut standing) = (0u64, 0.0f64, 0usize);
    for at in 0..job.writes {
        let command = Command {
            start: at * u64::from(job.bytes),
            bytes: job.bytes,
            write: true,
        };
        now += job.submit_us;
        let (done, _) = arm.serve(now + terms.behind_us, command);
        out.push_back((now, done));
        if out.len() == job.depth {
            let (issued, done) = out.pop_front().expect("a write to reap");
            now = now.max(done);
            waits.push(now - issued);
        }
        if job.fsync > 0 && (at + 1) % job.fsync == 0 {
            standing += out.iter().filter(|&&(_, done)| done > now).count();
            let end = arm.flush(now + terms.behind_us);
            flush_us += end - now;
            flushes += 1;
            now = end;
        }
    }
    let transfer = f64::from(job.bytes) / terms.track_bytes * terms.turn_us;
    let cycle = job.fsync.max(1) as f64;
    let each = now / job.writes as f64;
    Played {
        a_second: job.writes as f64 / now * 1e6,
        p50_ms: quantile(&mut waits, 0.5) / 1e3,
        p90_ms: quantile(&mut waits, 0.9) / 1e3,
        p99_ms: quantile(&mut waits, 0.99) / 1e3,
        flush_ms: flush_us / flushes.max(1) as f64 / 1e3,
        standing: standing as f64 / flushes.max(1) as f64,
        beyond_ms: (each - transfer) * cycle / 1e3,
    }
}

fn forms() -> [(&'static str, Terms); 4] {
    let fitted = Terms::fitted();
    let strict = Terms {
        strict: true,
        ..fitted
    };
    let sets = Terms {
        flush: FlushCost::Sets,
        ..Terms::write_cached()
    };
    [
        ("first", fitted),
        ("strict", strict),
        ("early", Terms::write_cached()),
        ("early-sets", sets),
    ]
}

fn within(read: f64, set: f64, hundredths: f64) -> bool {
    (read / set - 1.0).abs() * 100.0 <= hundredths
}

#[test]
fn outside_probe_prints_the_write_sets_under_each_form() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    for (name, terms) in forms() {
        for (depth, set, p50, p90, p99) in WRITE_SET {
            let read = play(terms, sequence(depth, 0));
            println!(
                "FLUSH write-set form={name} depth={depth} a_second={:.1} set={set} apart={:+.1} p50_ms={:.2} set_p50={p50} p50_apart={:+.1} p90_ms={:.2} set_p90={p90} p99_ms={:.2} set_p99={p99}",
                read.a_second,
                (read.a_second / set - 1.0) * 100.0,
                read.p50_ms,
                (read.p50_ms / p50 - 1.0) * 100.0,
                read.p90_ms,
                read.p99_ms,
            );
        }
        for (fsync, set, p50, p90) in PLACE_SET {
            let read = play(terms, sequence(32, fsync));
            println!(
                "FLUSH place-set form={name} fsync={fsync} a_second={:.1} set={set} apart={:+.1} write_p50_ms={:.1} set_p50={p50} p50_apart={:+.1} write_p90_ms={:.1} set_p90={p90} standing={:.1} flush_ms={:.2} beyond_ms={:.2}",
                read.a_second,
                (read.a_second / set - 1.0) * 100.0,
                read.p50_ms,
                (read.p50_ms / p50 - 1.0) * 100.0,
                read.p90_ms,
                read.standing,
                read.flush_ms,
                read.beyond_ms,
            );
        }
        for bytes in [4_096u32, 16_384, 258_048] {
            for depth in [1usize, 32] {
                let job = Fio {
                    bytes,
                    submit_us: submit_us(bytes),
                    ..sequence(depth, 1)
                };
                let read = play(terms, job);
                println!(
                    "FLUSH each form={name} bytes={bytes} depth={depth} a_second={:.1} flush_ms={:.2}",
                    read.a_second, read.flush_ms,
                );
            }
        }
    }
    for submit in [146.0f64, 170.0, 180.0, 181.0, 480.0] {
        let job = Fio {
            submit_us: submit,
            ..sequence(1, 0)
        };
        let read = play(Terms::write_cached(), job);
        println!(
            "FLUSH turnaround submit_us={submit} a_second={:.1} p50_ms={:.2}",
            read.a_second, read.p50_ms,
        );
    }
}

#[test]
fn neither_rule_of_the_arm_reads_both_the_write_set_and_the_flush_set() {
    let [(_, first), (_, strict), ..] = forms();
    let (alone, flushed) = (sequence(1, 0), sequence(32, 1));
    let (set_alone, set_flushed) = (WRITE_SET[0].1, PLACE_SET[0].1);
    assert!(within(play(first, alone).a_second, set_alone, 8.0));
    assert!(play(first, flushed).a_second > 2.9 * set_flushed);
    assert!(within(play(strict, flushed).a_second, set_flushed, 5.0));
    assert!(play(strict, alone).a_second < 0.35 * set_alone);
}

#[test]
fn a_write_acknowledged_early_keeps_the_sequence_at_the_jobs_turnaround_and_a_flush_breaks_it() {
    let early = Terms::write_cached();
    let alone = play(early, sequence(1, 0));
    assert!(within(alone.a_second, WRITE_SET[0].1, 5.0), "{alone:?}");
    assert!(within(alone.p50_ms, WRITE_SET[0].2, 5.0), "{alone:?}");
    for (depth, set, p50, _, _) in [WRITE_SET[3], WRITE_SET[4], WRITE_SET[5]] {
        let read = play(early, sequence(depth, 0));
        assert!(within(read.a_second, set, 5.0), "{depth}: {read:?}");
        assert!(within(read.p50_ms, p50, 7.0), "{depth}: {read:?}");
    }
    let flushed = play(early, sequence(32, 1));
    assert!(within(flushed.a_second, PLACE_SET[0].1, 5.0), "{flushed:?}");
    let turn_ms = early.turn_us / 1e3;
    assert!(within(flushed.beyond_ms, turn_ms, 2.0), "{flushed:?}");
    let late = Fio {
        submit_us: early.early_us - early.behind_us + 1.0,
        ..sequence(1, 0)
    };
    let broken = play(early, late);
    assert!(within(broken.a_second, flushed.a_second, 2.0), "{broken:?}");
}

#[test]
fn a_job_whose_flush_blocks_it_holds_at_the_disk_the_writes_between_two_flushes() {
    let early = Terms::write_cached();
    for ((fsync, _, p50, p90), standing) in PLACE_SET.into_iter().zip([1.0, 4.0, 8.0, 31.0, 31.0]) {
        let read = play(early, sequence(32, fsync));
        assert!((read.standing - standing).abs() < 0.01, "{fsync}: {read:?}");
        assert!(within(read.p50_ms, p50, 10.0), "{fsync}: {read:?}");
        let (wide, set_wide) = (read.p90_ms > 1.5 * read.p50_ms, p90 > 1.5 * p50);
        assert_eq!(
            (wide, set_wide),
            (fsync == 83, fsync == 83),
            "{fsync}: {read:?}"
        );
    }
    let deep = play(early, sequence(32, 0));
    assert!(within(deep.p50_ms, WRITE_SET[5].2, 7.0), "{deep:?}");
}

#[test]
fn a_flush_that_drains_costs_one_turn_and_the_flush_set_reads_more_as_it_covers_more() {
    let early = Terms::write_cached();
    let turn_ms = early.turn_us / 1e3;
    let mut over = Vec::new();
    for (fsync, set, _, _) in PLACE_SET {
        let read = play(early, sequence(32, fsync));
        assert!(within(read.beyond_ms, turn_ms, 2.0), "{fsync}: {read:?}");
        over.push((read.a_second / set - 1.0) * 100.0);
    }
    assert!(over[0].abs() < 2.0 && over[1] < 4.0, "{over:?}");
    assert!(over[2] > 10.0 && over[2] < 14.0, "{over:?}");
    assert!(over[3] < 5.0 && over[4] < 3.0, "{over:?}");
    assert!(FLUSH_SET.windows(2).all(|pair| pair[0].1 < pair[1].1));
}

#[test]
fn under_the_sets_curve_a_flush_holds_the_disk_for_the_sets_time_and_the_next_write_follows() {
    let sets = Terms {
        flush: FlushCost::Sets,
        ..Terms::write_cached()
    };
    let slower = sets.track_bytes / 1_048_576.0 * 1e6 / sets.turn_us / 261.2;
    for ((fsync, set, _, _), (mib, us)) in PLACE_SET.into_iter().zip(FLUSH_SET) {
        assert_eq!(fsync as f64, mib);
        let read = play(sets, sequence(32, fsync));
        let between = (SUBMIT_MIB_US + sets.behind_us) / 1e3;
        assert!(
            within(read.beyond_ms - between, us / 1e3, 1.0),
            "{fsync}: {read:?}"
        );
        assert!(read.a_second < set && read.a_second > set * slower * 0.99);
    }
    assert_eq!(flush_set_us(0), 0.0);
    assert_eq!(flush_set_us(4_096), FLUSH_SET[0].1);
    assert_eq!(
        flush_set_us(6 << 20),
        (FLUSH_SET[1].1 + FLUSH_SET[2].1) / 2.0
    );
    assert_eq!(flush_set_us(1 << 30), FLUSH_SET[4].1);
    let mut arm = Arm::new(sets, 1.0);
    let write = |at: u64| Command {
        start: at * u64::from(MIB),
        bytes: MIB,
        write: true,
    };
    let transfer = f64::from(MIB) / sets.track_bytes * sets.turn_us;
    let (first, _) = arm.serve(0.0, write(0));
    let end = arm.flush(first);
    assert!((end - (first + sets.early_us + FLUSH_SET[0].1)).abs() < 1e-6);
    assert_eq!(arm.flush(end + 5.0), end + 5.0);
    let (second, _) = arm.serve(end + 1_000.0, write(1));
    assert!((second - (end + 1_000.0 + transfer - sets.early_us)).abs() < 1e-6);
    let (third, _) = arm.serve(second + 1_000.0, write(2));
    assert!(third - second > transfer + 1_000.0);
}

#[test]
fn a_flush_ends_when_the_platter_holds_the_bytes_taken_before_it_and_a_write_behind_it_waits() {
    let early = Terms::write_cached();
    let mut arm = Arm::new(early, 1.0);
    let write = |at: u64| Command {
        start: at * u64::from(MIB),
        bytes: MIB,
        write: true,
    };
    let transfer = f64::from(MIB) / early.track_bytes * early.turn_us;
    let (first, _) = arm.serve(0.0, write(0));
    let (second, _) = arm.serve(10.0, write(1));
    assert!((second - first - transfer).abs() < 1e-6);
    assert!(arm.follows(second + early.early_us, write(2)));
    assert!(!arm.follows(second + early.early_us + 1.0, write(2)));
    assert!(!arm.follows(second, write(3)));
    let end = arm.flush(first);
    assert!((end - (second + early.early_us)).abs() < 1e-6);
    assert_eq!(arm.unflushed, 0);
    let (third, _) = arm.serve(end + 20.0, write(2));
    let waited = third + early.early_us - end - transfer;
    assert!((waited - early.turn_us).abs() < 1.0, "{waited}");
    assert_eq!(arm.unflushed, u64::from(MIB));
    let small = Command {
        start: 3 * u64::from(MIB),
        bytes: 4_096,
        write: true,
    };
    let reached = third + early.early_us;
    assert_eq!(arm.serve(reached, small).0, reached);
}

fn beside(terms: Terms, depth: usize, period_us: f64, bytes: u32, writes: u64) -> (f64, f64, f64) {
    let mut arm = Arm::new(terms, 1.0);
    let mut out: VecDeque<(f64, f64)> = VecDeque::new();
    let (mut now, mut due) = (0.0f64, period_us);
    let (mut flushes, mut held_us, mut covered) = (0u64, 0.0f64, 0u64);
    for at in 0..writes {
        while due <= now {
            covered += arm.unflushed;
            let reach = due + terms.behind_us;
            held_us += arm.flush(reach) - reach;
            flushes += 1;
            due += period_us;
        }
        let command = Command {
            start: at * u64::from(bytes),
            bytes,
            write: true,
        };
        now += submit_us(bytes);
        let (done, _) = arm.serve(now + terms.behind_us, command);
        out.push_back((now, done));
        if out.len() == depth {
            let (_, done) = out.pop_front().expect("a write to reap");
            now = now.max(done);
        }
    }
    let count = flushes.max(1) as f64;
    (
        writes as f64 / now * 1e6,
        held_us / count / 1e3,
        covered as f64 / count / 1_048_576.0,
    )
}

#[test]
fn outside_probe_prints_a_writer_beside_a_flusher_and_flushed_writes_by_size() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    let [_, _, (_, early), (_, sets)] = forms();
    for (name, terms) in [("early", early), ("early-sets", sets)] {
        for depth in [1usize, 8, 32] {
            for period in [10_000.0f64, 50_000.0, 200_000.0, 1_000_000.0] {
                let (a_second, flush_ms, mib) = beside(terms, depth, period, MIB, 21_248);
                println!(
                    "FLUSH beside form={name} depth={depth} period_ms={} writes_a_second={a_second:.1} flush_ms={flush_ms:.2} covered_mib={mib:.2}",
                    period / 1e3,
                );
            }
        }
        for bytes in [16_384u32, 258_048] {
            for fsync in [1u64, 4, 8, 32] {
                let job = Fio {
                    bytes,
                    submit_us: submit_us(bytes),
                    ..sequence(32, fsync)
                };
                let read = play(terms, job);
                println!(
                    "FLUSH sized form={name} bytes={bytes} fsync={fsync} writes_a_second={:.1} mb_a_second={:.2} beyond_ms={:.2}",
                    read.a_second,
                    read.a_second * f64::from(bytes) / 1e6,
                    read.beyond_ms,
                );
            }
        }
    }
}

#[test]
fn a_flusher_beside_a_writer_costs_nothing_where_the_flush_drains_and_the_sets_time_where_it_holds()
{
    let [_, _, (_, early), (_, sets)] = forms();
    let alone = play(early, sequence(8, 0)).a_second;
    let (drained, held_ms, _) = beside(early, 8, 50_000.0, MIB, 21_248);
    assert!(within(drained, alone, 0.1) && held_ms < 32.0, "{drained}");
    let (curve, held_ms, mib) = beside(sets, 8, 50_000.0, MIB, 21_248);
    let each = flush_set_us((mib * 1_048_576.0) as u64) / 1e3;
    assert!(mib > 8.0 && mib < 13.0, "{mib}");
    assert!(held_ms > each && held_ms < each + 32.0, "{held_ms} {each}");
    assert!(within(curve, alone * (1.0 - each / 50.0), 3.0), "{curve}");
}

#[test]
fn the_closed_loop_keeps_a_sequence_of_writes_whose_acknowledgment_leads_the_loops_turnaround() {
    let alone = Flight {
        requests: 1,
        reads: 1,
        writes: 1,
        fill: 1,
    };
    let (commands, ends) = in_sequence(MIB, 400, true);
    let early = Terms::write_cached();
    let kept = job(early, alone, &commands, &ends);
    let transfer = f64::from(MIB) / early.track_bytes * early.turn_us;
    assert!(within(kept.a_second, 1e6 / transfer, 1.0), "{kept:?}");
    let late = Terms {
        early_us: early.behind_us - 1.0,
        ..early
    };
    let broken = job(late, alone, &commands, &ends);
    let waited = 1e6 / (transfer + early.turn_us);
    assert!(within(broken.a_second, waited, 1.0), "{broken:?}");
}
