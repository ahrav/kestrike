//! The test uses per-unit held flags as an independent reference for `reserve_span`.

use super::super::budget::WorkBudget;
use super::super::seeded::SplitMix64;
use super::allocator_tests::Tables;
use super::outside_span::{SPAN_FIT, SPAN_LOG, span_log};
use super::{ExtentLocator, ExtentRefusal, HeldPhase};

const METADATA_UNITS: u64 = 3;
const UNITS: u32 = 63;
const POOL: u64 = 1 << 15;

struct Object {
    owner: u64,
    left: u32,
    extents: Vec<ExtentLocator>,
}

fn free_runs(held: &[bool]) -> Vec<(u64, u64)> {
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (unit, &taken) in held.iter().enumerate() {
        match runs.last_mut() {
            Some((start, len)) if !taken && *start + *len == unit as u64 => *len += 1,
            _ if !taken => runs.push((unit as u64, 1)),
            _ => {}
        }
    }
    runs
}

fn end(locator: ExtentLocator) -> u64 {
    locator.start_unit() + u64::from(locator.len_units())
}

fn free_from(held: &[bool], unit: u64) -> u64 {
    let from = held.iter().skip(unit as usize);
    from.take_while(|&&taken| !taken).count() as u64
}

/// With `SPAN_FIT` 4, a successful pass starts at the previous extent's end if at least `UNITS` consecutive units are free there.
#[test]
fn span_passes_keep_the_free_set_and_the_index_whole() {
    for setting in [2u8, 3, 4] {
        SPAN_FIT.with(|fit| fit.set(setting));
        SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        let mut tables = Tables::new(POOL, 4096);
        let mut allocator = tables.init();
        let mut held = vec![false; POOL as usize];
        let mut draws = SplitMix64::new(u64::from(setting));
        let (mut placing, mut placed): (Vec<Object>, Vec<Object>) = (Vec::new(), Vec::new());
        let (mut owner, mut taken_units) = (0u64, 0u64);
        for step in 0..12_000u32 {
            if placing.len() < 4 {
                owner += 1;
                let left = 2 + (draws.next_u64() % 16) as u32;
                placing.push(Object {
                    owner,
                    left,
                    extents: Vec::new(),
                });
            }
            let at = (draws.next_u64() % placing.len() as u64) as usize;
            let object = &mut placing[at];
            let count = (1 + draws.next_u64() % 3).min(u64::from(object.left)) as u32;
            let left = u64::from(UNITS) * u64::from(object.left);
            let limit = allocator.bound_for(left);
            let mut budget = WorkBudget::new(limit);
            let goal = object.extents.last().map(|&last| end(last));
            let pass = (UNITS, count);
            let spanned =
                allocator.reserve_span(object.owner, pass, 0, None, left, limit, &mut budget);
            let reserved = match spanned {
                Some(reserved) => reserved,
                None => allocator.reserve_run(UNITS, count, 0, None, limit, &mut budget),
            };
            let mut refused = false;
            match reserved {
                Ok(run) => {
                    assert!(allocator.work <= limit, "{setting} {step}");
                    assert_eq!(budget.counters().visits, allocator.work);
                    let first = run.first.start_unit();
                    if let (4, Some(goal)) = (setting, goal)
                        && free_from(&held, goal) >= u64::from(UNITS)
                    {
                        assert_eq!(first, goal, "{setting} {step}");
                    }
                    for index in 0..u64::from(run.taken) {
                        let start = first + index * u64::from(UNITS);
                        for unit in start..start + u64::from(UNITS) {
                            assert!(!std::mem::replace(&mut held[unit as usize], true));
                        }
                        object
                            .extents
                            .push(ExtentLocator::new(start, UNITS).unwrap());
                    }
                    taken_units += u64::from(run.taken * UNITS);
                    object.left -= run.taken;
                    span_log(object.owner, &run, allocator.work, limit, object.left == 0);
                    if object.left == 0 {
                        placed.push(placing.swap_remove(at));
                    }
                }
                Err(ExtentRefusal::NoFit { .. }) => {
                    let longest = free_runs(&held).iter().map(|run| run.1).max();
                    assert!(longest.unwrap_or(0) < u64::from(UNITS), "{setting} {step}");
                    refused = true;
                }
                Err(refusal) => panic!("{setting} {step}: {refusal:?}"),
            }
            while !placed.is_empty() && (refused || taken_units * 16 > POOL * 15) {
                refused = false;
                let gone = placed.swap_remove((draws.next_u64() % placed.len() as u64) as usize);
                for locator in gone.extents {
                    allocator.release(locator, HeldPhase::Reserved, 0).unwrap();
                    let units = locator.start_unit()..end(locator);
                    units.for_each(|unit| held[unit as usize] = false);
                    taken_units -= u64::from(UNITS);
                }
            }
            if step % 16 == 0 {
                allocator.check(METADATA_UNITS);
                assert_eq!(allocator.free_set(), free_runs(&held), "{setting} {step}");
            }
        }
        let log = SPAN_LOG.with(|log| std::mem::take(&mut *log.borrow_mut()));
        let paths = (log.passes, log.goal, log.keyed, log.longest, log.missed);
        assert!(log.keyed > 100, "{setting} {paths:?}");
        assert_eq!(log.longest > 100, setting > 2, "{setting} {paths:?}");
        assert_eq!(log.goal > 100, setting == 4, "{setting} {paths:?}");
        println!("SPANPATHS setting={setting} {paths:?}");
    }
    SPAN_FIT.with(|fit| fit.set(0));
}
