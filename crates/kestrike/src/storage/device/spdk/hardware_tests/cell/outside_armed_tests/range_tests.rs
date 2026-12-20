//! The probe compares concurrent gets of consecutive single-extent objects with one get of a full 17-extent object on the arm model's disk.

use super::*;

const SPAN: u64 = 17;
const FIRST_PART: u64 = 4;
const COMMAND: u64 = 254_464;

#[derive(Debug, Clone, Copy)]
struct Ranged {
    ranges: usize,
    hits: usize,
    commands: f64,
    moves: f64,
    bytes: f64,
    mean_us: f64,
    p99_us: f64,
}

/// The probe schedules one range every 10 s. For `extents == 1`, each range starts `group` gets together at consecutive keys beginning at `FIRST_PART` within a span. For `extents == SPAN`, callers use `group == 1` to read one whole object per range.
fn ranged(
    extents: u64,
    objects: u64,
    group: usize,
    form: (u32, usize, u32),
    terms: Terms,
) -> Ranged {
    let record = record_of(form.0, form.1, form.2);
    let spans = shuffled(objects, 43);
    let keys: Vec<u64> = match extents {
        1 => (spans.iter())
            .flat_map(|&span| (0..group as u64).map(move |part| span * SPAN + FIRST_PART + part))
            .collect(),
        _ => spans,
    };
    let tape = grouped(&keys, group, 10e6);
    let mut reading = None;
    bench(
        extents,
        (objects * SPAN / extents, 0),
        Some(&record),
        terms,
        &mut |drive, places| {
            let played = drive.play(&tape);
            let got = gets(&played, &tape, places);
            let mut waits: Vec<f64> = (played.ends.chunks(group))
                .map(|ends| {
                    ends.iter().map(|end| end.end_us).fold(0.0, f64::max) - ends[0].start_us
                })
                .collect();
            let reads = played.served.iter().filter(|served| !served.command.write);
            let bytes: u64 = reads.map(|served| u64::from(served.command.bytes)).sum();
            let count = waits.len() as f64;
            reading = Some(Ranged {
                ranges: waits.len(),
                hits: (played.ends.iter())
                    .filter(|end| end.outcome == Outcome::Hit)
                    .count(),
                commands: got.iter().map(|got| f64::from(got.commands)).sum::<f64>() / count,
                moves: got.iter().map(|got| f64::from(got.moves)).sum::<f64>() / count,
                bytes: bytes as f64 / count,
                mean_us: mean(waits.iter().copied()),
                p99_us: quantile(&mut waits, 0.99),
            });
        },
    );
    reading.expect("a reading")
}

/// `(name, buffer bytes, read commands, commands ahead)`.
const WAYS: [(&str, u32, usize, u32); 3] = [
    ("extent-ahead", 262_144, 16, 1),
    ("extent", 262_144, 8, 0),
    ("16k-4", 16_384, 4, 0),
];

#[test]
fn outside_probe_prints_a_range_as_parts_and_as_a_whole_object_on_the_arm() {
    if !asked() {
        return;
    }
    let objects: u64 = setting("OUTSIDE_RANGE_OBJECTS", 100);
    let terms = asked_terms();
    for (name, buffer, reads, ahead) in WAYS {
        let form = (buffer, reads, ahead);
        let mut rows = vec![(
            "whole",
            SPAN as usize,
            ranged(SPAN, objects, 1, form, terms),
        )];
        for group in [1usize, 2, 4, 8] {
            rows.push(("parts", group, ranged(1, objects, group, form, terms)));
        }
        for (way, extents, read) in rows {
            println!(
                "RANGE form={name} skip={} way={way} extents_read={extents} ranges={} hits={} commands={:.1} moves={:.3} bytes={:.0} mean_ms={:.2} p99_ms={:.2}",
                terms.skip,
                read.ranges,
                read.hits,
                read.commands,
                read.moves,
                read.bytes,
                read.mean_us / 1e3,
                read.p99_us / 1e3,
            );
        }
    }
}

#[test]
fn a_range_read_as_parts_of_one_extent_reads_its_own_extents_and_the_whole_object_reads_all_seventeen()
 {
    let fitted = Terms::fitted();
    let form = (262_144, 16, 1);
    let whole = ranged(SPAN, 24, 1, form, fitted);
    assert_eq!((whole.ranges, whole.hits), (24, 24), "{whole:?}");
    assert_eq!(whole.commands, SPAN as f64, "{whole:?}");
    assert_eq!(whole.bytes, (SPAN * COMMAND) as f64, "{whole:?}");
    let parts = ranged(1, 24, 4, form, fitted);
    assert_eq!((parts.ranges, parts.hits), (24, 96), "{parts:?}");
    assert_eq!(parts.commands, 4.0, "{parts:?}");
    assert_eq!(parts.bytes, (4 * COMMAND) as f64, "{parts:?}");
    assert!(parts.mean_us < whole.mean_us, "{parts:?} {whole:?}");
}
