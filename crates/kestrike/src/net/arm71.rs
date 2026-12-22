use std::cell::Cell;
use std::sync::OnceLock;

use super::arm70::Draw;

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn group() -> u64 {
    static GROUP: OnceLock<u64> = OnceLock::new();
    *GROUP.get_or_init(|| number("GROUP71", 0))
}

#[inline]
pub(crate) fn peek_bits() -> u64 {
    static BITS: OnceLock<u64> = OnceLock::new();
    *BITS.get_or_init(|| number("PEEK71", 0))
}

pub(crate) fn slots(fixture: u32) -> u32 {
    fixture.max(group() as u32)
}

pub(crate) fn owner(mut config: crate::net::owner::OwnerConfig) -> crate::net::owner::OwnerConfig {
    let k = group() as u32;
    config.caps.slots = config.caps.slots.max(k);
    config.serve.slots = config.serve.slots.max(k);
    config.request_slots = config.request_slots.max(k);
    config.peer_requests = config.peer_requests.max(k);
    config
}

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static GROUPS: Cell<u64> = const { Cell::new(0) };
    static POSITION: Cell<u64> = const { Cell::new(0) };
    static SIZES: [Cell<u64>; 9] = const { [const { Cell::new(0) }; 9] };
    static BEFORE: [Cell<u64>; 3] = const { [const { Cell::new(0) }; 3] };
}

pub(crate) fn gate(empty: bool) -> bool {
    if group() == 0 {
        return true;
    }
    OPEN.set(empty);
    if empty {
        group_opened();
        POSITION.set(0);
    }
    empty
}

pub(crate) fn admitted() {
    if group() != 0 {
        POSITION.set(POSITION.get() + 1);
    }
}

pub(crate) fn shut() {
    if group() == 0 || !OPEN.get() {
        return;
    }
    let size = POSITION.get();
    if size > 0 {
        GROUPS.set(GROUPS.get() + 1);
        SIZES.with(|sizes| {
            let at = size.min(8) as usize;
            sizes[at].set(sizes[at].get() + 1);
        });
    }
    OPEN.set(false);
}

pub(crate) fn effective(next: u64) -> u64 {
    let k = group();
    if k == 0 {
        return next;
    }
    match super::arm70::conf().draw {
        Draw::Twice => {
            let g = GROUPS.get();
            2 * ((g / 2) * k + POSITION.get()) + (g & 1)
        }
        _ => next,
    }
}

pub(crate) fn report(arm: &str, pass: u64, frames: u64, datagrams: u64, tags: u64) {
    let now = [frames, datagrams, tags];
    let moved: Vec<u64> = BEFORE.with(|before| {
        now.iter()
            .zip(before.iter())
            .map(|(now, before)| {
                let moved = now - before.get();
                before.set(*now);
                moved
            })
            .collect()
    });
    let sizes: Vec<u64> = SIZES.with(|sizes| {
        sizes
            .iter()
            .map(|cell| {
                let count = cell.get();
                cell.set(0);
                count
            })
            .collect()
    });
    println!(
        "PAIRPROF71 arm={arm} pass={pass} group={} peek={} get_frames={} get_datagrams={} window_tags={} sizes={:?}",
        group(),
        peek_bits(),
        moved[0],
        moved[1],
        moved[2],
        sizes,
    );
}

type Classifier = Box<dyn Fn(&[u8; 32]) -> Option<bool>>;

thread_local! {
    static CLASSIFIER: std::cell::RefCell<Option<Classifier>> = const { std::cell::RefCell::new(None) };
    static CLASSES: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn place() -> u8 {
    static PLACE: OnceLock<u8> = OnceLock::new();
    *PLACE.get_or_init(|| match std::env::var("PLACE71").as_deref() {
        Ok("in") => 1,
        Ok("out") => 2,
        Ok("count") => 3,
        Ok("") | Err(_) => 0,
        Ok(other) => panic!("a placement {other}"),
    })
}

pub(crate) fn set_classifier(classifier: Classifier) {
    CLASSIFIER.with(|slot| *slot.borrow_mut() = Some(classifier));
}

pub(crate) fn classify_all() {
    let classifier = CLASSIFIER.with(|slot| slot.borrow_mut().take());
    let (Some(classifier), true) = (classifier, place() != 0) else {
        return;
    };
    let classes: Vec<u8> = (0..super::arm70::keys())
        .map(|index| match classifier(&super::arm70::key(index)) {
            Some(false) => 1,
            Some(true) => 2,
            None => 0,
        })
        .collect();
    let count = |class: u8| classes.iter().filter(|found| **found == class).count();
    println!(
        "PAIRPROF71 classes keys={} unknown={} inside={} outside={}",
        classes.len(),
        count(0),
        count(1),
        count(2),
    );
    CLASSES.with(|slot| *slot.borrow_mut() = classes);
}

pub(crate) fn placed(index: u64) -> u64 {
    let want = place();
    if want == 0 || want == 3 {
        return index;
    }
    CLASSES.with(|slot| {
        let classes = slot.borrow();
        let count = classes.len() as u64;
        let mut at = index;
        for _ in 0..count {
            if classes[at as usize] == want {
                return at;
            }
            at = (at + 1) % count;
        }
        index
    })
}

const PLACES: usize = 10;

thread_local! {
    static PLACE: Cell<usize> = const { Cell::new(0) };
    static PLACED: [[Cell<u64>; PLACES]; 2] = const { [const { [const { Cell::new(0) }; PLACES] }; 2] };
    static PLACED_POLLS: [[Cell<u64>; PLACES]; 2] = const { [const { [const { Cell::new(0) }; PLACES] }; 2] };
    static WINDOWS: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
}

#[inline]
pub(crate) fn poll_at(side: usize, phase: usize, ticks: u64) {
    if side != 0 || group() == 0 {
        return;
    }
    let place = PLACE.get();
    PLACE.set(place + 1);
    let at = place.min(PLACES - 1);
    PLACED.with(|sums| sums[phase & 1][at].set(sums[phase & 1][at].get() + ticks));
    PLACED_POLLS.with(|sums| sums[phase & 1][at].set(sums[phase & 1][at].get() + 1));
}

pub(crate) fn group_opened() {
    PLACE.set(0);
}

pub(crate) fn report_places(arm: &str, pass: u64, prepared: u64, gets: u64) {
    let moved: Vec<u64> = WINDOWS.with(|before| {
        [prepared, gets]
            .iter()
            .zip(before.iter())
            .map(|(now, before)| {
                let moved = now - before.get();
                before.set(*now);
                moved
            })
            .collect()
    });
    println!("PAIRPROF71W arm={arm} pass={pass} windows_prepared={} window_gets={}", moved[0], moved[1]);
    for phase in 0..2 {
        let row: Vec<String> = (0..PLACES)
            .map(|at| {
                let ticks = PLACED.with(|sums| sums[phase][at].replace(0));
                let polls = PLACED_POLLS.with(|sums| sums[phase][at].replace(0));
                format!("{:.1}:{polls}", ticks as f64 / polls.max(1) as f64)
            })
            .collect();
        println!("PAIRPROF71P arm={arm} pass={pass} phase={phase} places={}", row.join(","));
    }
}
