use super::controls::Step;
use super::{Deltas, Input, accepted, at, catalog, controls, evaluate, report, row};
use crate::failover::report::{Gauge, Holdings, VolumeEntry};

const NEVER: [usize; 0] = [];

fn places(id: &str, severity: &str, inputs: &[Input]) -> Vec<usize> {
    let fired = evaluate(&row(&catalog(), id), inputs, Deltas::ResetAware);
    (fired.iter())
        .map(|fired| {
            assert_eq!(fired.severity, severity, "{id}");
            let raised = |input: &Input| at(input) == fired.at_us;
            inputs.iter().position(raised).unwrap()
        })
        .collect()
}

fn failed(count: u8) -> VolumeEntry {
    VolumeEntry {
        read_errors: Some(count),
        write_errors: Some(count),
        ..controls::owner()
    }
}

fn former(entry: VolumeEntry) -> Step {
    Step::Former {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: vec![entry],
    }
}

#[test]
fn one_rise_fires_the_byte_row_on_a_report_of_schema_12_and_the_wide_row_on_one_of_schema_13() {
    let twelve = [0, 1].map(|count| former(failed(count)));
    let thirteen = [0, 1].map(|count| {
        report(VolumeEntry {
            read_failed: Some(count.into()),
            write_failed: Some(count.into()),
            ..failed(count)
        })
    });
    let [twelve, thirteen] = [twelve, thirteen].map(|steps| accepted("one rise", &steps));
    for (byte, wide) in [
        ("read-failed-byte", "read-failed"),
        ("write-failed-byte", "write-failed"),
    ] {
        assert_eq!(places(byte, "ticket", &twelve), [1], "{byte}");
        assert_eq!(places(wide, "ticket", &twelve), NEVER, "{wide}");
        assert_eq!(places(byte, "ticket", &thirteen), NEVER, "{byte}");
        assert_eq!(places(wide, "ticket", &thirteen), [1], "{wide}");
    }
}

#[test]
fn a_wide_row_fires_on_the_first_of_consecutive_rises_and_on_each_report_at_its_count_s_largest_value()
 {
    const MOST: u32 = 4_294_967_294;
    let states = |counts: &[Option<u32>]| {
        let steps: Vec<Step> = (counts.iter())
            .map(|&count| {
                report(VolumeEntry {
                    read_failed: count,
                    write_failed: count,
                    holds_refused: count,
                    ..controls::owner()
                })
            })
            .collect();
        accepted("wide counts", &steps)
    };
    for (id, severity) in [
        ("read-failed", "ticket"),
        ("write-failed", "ticket"),
        ("holds-refused", "page"),
    ] {
        let on = |counts: &[u32]| {
            let counts: Vec<Option<u32>> = counts.iter().copied().map(Some).collect();
            places(id, severity, &states(&counts))
        };
        assert_eq!(on(&[0, 1, 1]), [1], "{id}");
        assert_eq!(on(&[0, 1, 2, 2, 3]), [1, 4], "{id}");
        assert_eq!(on(&[253, 254, 254, 254]), [1], "{id}");
        assert_eq!(on(&[MOST - 1; 3]), NEVER, "{id}");
        assert_eq!(on(&[MOST - 1, MOST, MOST]), [1, 2], "{id}");
        assert_eq!(on(&[MOST]), [0], "{id}");
        let unknown = states(&[Some(0), None, None]);
        assert_eq!(places(id, severity, &unknown), NEVER, "{id}");
    }
}

#[test]
fn a_failed_write_whose_extent_the_hold_set_took_pages_nobody() {
    let steps = [0, 1].map(|count| {
        report(VolumeEntry {
            write_failed: Some(count),
            holds_refused: Some(0),
            ..controls::owner()
        })
    });
    let inputs = accepted("a held extent", &steps);
    assert_eq!(places("write-failed", "ticket", &inputs), [1]);
    assert_eq!(places("holds-refused", "page", &inputs), NEVER);
}

#[test]
fn the_slot_bound_row_fires_on_the_third_report_of_a_run_and_a_report_off_either_bound_ends_the_run()
 {
    let bound = Holdings {
        members: Some(131_008),
        free_slots: Some(64),
        free_units: Gauge::known(100_000, 1_000_000),
        slots_floor: Some(true),
    };
    let on = |held: &[Holdings]| {
        let steps: Vec<Step> = (held.iter())
            .map(|&holdings| {
                report(VolumeEntry {
                    holdings,
                    ..controls::owner()
                })
            })
            .collect();
        places("volume-slot-bound", "ticket", &accepted("holdings", &steps))
    };
    assert_eq!(on(&[bound; 2]), NEVER);
    assert_eq!(on(&[bound; 9]), [2]);
    let floor = |slots_floor| Holdings {
        slots_floor,
        ..bound
    };
    let units = |free_units| Holdings {
        free_units,
        ..bound
    };
    let roomy = Holdings {
        slots_floor: Some(false),
        ..units(Gauge::known(900_000, 1_000_000))
    };
    for off in [
        roomy,
        floor(Some(false)),
        floor(None),
        units(Gauge::known(99_999, 1_000_000)),
        units(Gauge::Unavailable),
    ] {
        assert_eq!(on(&[off; 9]), NEVER, "{off:?}");
        assert_eq!(on(&[bound, bound, off, bound, bound]), NEVER, "{off:?}");
        let again = [bound, bound, bound, off, bound, bound, bound];
        assert_eq!(on(&again), [2, 6], "{off:?}");
    }
}
