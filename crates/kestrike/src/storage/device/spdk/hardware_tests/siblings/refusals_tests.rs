use std::sync::atomic::{AtomicBool, Ordering};

use super::super::cell::phases::Plan;
use super::super::cell::sim::Sim;
use super::owners::{Owner, Range, Void, apart, run};
use super::owners_tests::{Bench, GIB, plan};

fn range(name: &str, base: u64, length: u64) -> Range {
    Range {
        name: name.to_owned(),
        base,
        length,
    }
}

#[test]
fn ranges_that_touch_are_refused_ahead_of_any_thread() {
    let (bench, whole) = (Bench::new(2), plan());
    let started = AtomicBool::new(false);
    let owner = |at: usize, base: u64| {
        let noted = |_: &mut Sim<'_>| started.store(true, Ordering::Relaxed);
        Owner {
            range: range(&bench.range(at).name, base, GIB),
            processor: None,
            phases: bench.phases(at, &whole, noted, 0),
        }
    };
    let [one, other] = [bench.range(0).name, bench.range(1).name];
    let touch = Void::Ranges(format!("the ranges {one} and {other} touch"));
    let refused = run(vec![owner(0, 0), owner(1, GIB - 4096)]).map(drop);
    assert_eq!(refused, Err(touch));
    assert!(!started.load(Ordering::Relaxed));
    let touch = |ranges: &[Range]| apart(ranges).unwrap_err();
    let first = range("a", 4096, 8192);
    assert_eq!(apart(&[first.clone(), range("b", 12_288, 4096)]), Ok(()));
    assert_eq!(apart(&[first.clone(), range("b", 0, 4096)]), Ok(()));
    for (base, length) in [(12_287, 4096), (0, 4097), (8192, 1), (0, u64::MAX)] {
        let pair = [first.clone(), range("b", base, length)];
        assert_eq!(touch(&pair), "the ranges a and b touch", "{base} {length}");
    }
    let named = [first.clone(), range("a", 1 << 40, 4096)];
    assert_eq!(touch(&named), "two ranges are named a");
    let empty = "the range b is empty or ends past u64::MAX";
    assert_eq!(touch(&[range("b", 4096, 0)]), empty);
    assert_eq!(touch(&[range("b", 2, u64::MAX)]), empty);
    let five: Vec<Range> = (0..5)
        .map(|at| range(&format!("r{at}"), at * 4096, 4096))
        .collect();
    assert_eq!(apart(&five[..4]), Ok(()));
    assert_eq!(touch(&five), "a drive takes one to 4 owners");
    assert_eq!(touch(&[]), "a drive takes one to 4 owners");
}

fn void(bench: &Bench, owner: usize, what: &str) -> Void {
    Void::Owner {
        owner,
        range: bench.range(owner).name,
        what: what.to_owned(),
        unproven: false,
    }
}

#[test]
fn an_owner_that_fails_its_start_voids_the_run_by_name() {
    let (bench, whole) = (Bench::new(2), plan());
    let refusing = |sim: &mut Sim<'_>| sim.store_refuses = true;
    let unopened = Owner {
        phases: bench.phases(1, &whole, refusing, 0),
        ..bench.owner(1, &whole)
    };
    let refused = run(vec![bench.owner(0, &whole), unopened]).map(drop);
    let Err(Void::Owner {
        owner, range, what, ..
    }) = refused
    else {
        panic!("a run with an owner that opened no tenure gave its figures");
    };
    assert_eq!((owner, range), (1, bench.range(1).name));
    assert!(what.starts_with("open refused store"), "{what}");

    let bench = Bench::new(2);
    let unpinned = Owner {
        processor: Some(usize::MAX),
        ..bench.owner(0, &whole)
    };
    let refused = run(vec![unpinned, bench.owner(1, &whole)]).map(drop);
    let what = format!("start: CPU {} is past the affinity mask", usize::MAX);
    assert_eq!(refused, Err(void(&bench, 0, &what)));
}

#[test]
fn an_owner_stopped_in_a_phase_voids_the_run_by_name() {
    let (bench, whole) = (Bench::new(1), plan());
    let alone = run(vec![bench.owner(0, &whole)]).unwrap();
    let text = alone[0].samples.text();
    let steady = text.find("{\"phase\":\"steady\"").unwrap();
    let lines = text[steady..].split_inclusive('\n').take(2);
    let limit = (steady + lines.map(str::len).sum::<usize>()) as u64;
    let cut = Plan {
        samples_limit: limit,
        ..plan()
    };
    let bench = Bench::new(2);
    let refused = run(vec![bench.owner(0, &whole), bench.owner(1, &cut)]).map(drop);
    let what = format!("samples: the file would pass {limit} bytes");
    assert_eq!(refused, Err(void(&bench, 1, &what)));
}
