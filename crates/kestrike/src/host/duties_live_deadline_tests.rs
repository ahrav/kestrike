use super::*;
use crate::storage::portable::plant::{Plant, plant};

fn timed_under(seed: u64, (clock, idle): ((u64, u32), bool), rates: Rates, steps: u64) -> Chain {
    let site = Site {
        idle,
        ..Site::clocked(seed, clock)
    };
    chain_on(site, PLAIN, (seed, rates, steps))
}

const STEADY: HostClock = HostClock {
    rate_ppb: 0,
    low_ns: 1_000_000,
    high_ns: 1_000_000,
    skew_ns: 0,
    trusted: true,
};

fn filled(book: &Book) -> Vec<(u8, u64)> {
    (book.held.iter())
        .filter(|(_, version)| **version > 0)
        .map(|(n, version)| (*n, *version))
        .collect()
}

fn serves(served: &Served, (n, version): (u8, u64)) -> bool {
    served.first.get(&n).copied().flatten() == Some(version)
}

#[test]
fn fills_published_under_an_untrusted_reading_are_left_out_by_the_next_load_with_no_row() {
    let mut site = Site::timed(11);
    site.clock = Some(STEADY);
    let dark = HostClock {
        trusted: false,
        ..STEADY
    };
    let tenure = Tenure {
        swap: Some((1, dark)),
        ..WORK
    };
    let first = live(site.incarnate(
        tenure,
        "the tenure whose provider stops being trusted",
        None,
    ));
    assert_eq!(first.exit, Exit::Stopped);
    let (fills, pairless) = (first.counts.fills, first.counts.clock.absent[0]);
    assert!(fills > 10 && pairless >= fills, "{fills} {pairless}");
    let clocked = |rows: &[(&str, usize)]| {
        rows.iter()
            .any(|(row, _)| row.contains("clock") || row.contains("load"))
    };
    let rows = firing(&first.entries);
    assert!(!clocked(&rows), "{rows:?}");
    let filled = filled(&site.book);
    assert!(filled.len() > 5, "{filled:?}");
    site.clock = Some(STEADY);
    let second = live(site.incarnate(READ, "the next load", None));
    let back: Vec<&(u8, u64)> = (filled.iter())
        .filter(|object| serves(&second, **object))
        .collect();
    assert!(back.is_empty(), "{back:?}");
    let report = second.warm.as_ref().expect("the load's report");
    assert!(report.warm.omitted >= filled.len() as u64);
    assert!(!clocked(&firing(&second.entries)));
    println!(
        "dark: FILLs acknowledged {fills}, publications with no pair {pairless}, objects held at the stop {}, served by the next load 0, omitted {}, installed {}, rows of the tenure {rows:?}, of the next load {:?}",
        filled.len(),
        report.warm.omitted,
        report.warm.installed,
        firing(&second.entries)
    );
}

#[test]
fn pairs_written_under_a_reading_ahead_of_true_time_hold_both_hosts_until_true_time_passes_them() {
    let span = 60 * SECOND;
    let mut site = Site::timed(12);
    site.clock = Some(STEADY);
    let ahead = HostClock {
        skew_ns: span as i64,
        ..STEADY
    };
    let tenure = Tenure {
        swap: Some((1, ahead)),
        ..WORK
    };
    let first = live(site.incarnate(tenure, "the tenure whose reading stands ahead", None));
    assert_eq!(first.exit, Exit::Stopped);
    let written = filled(&site.book);
    let wrote = site.time.as_ref().expect("a timeline").truth;
    let starts = [
        ("the owner's restart", SECOND, false),
        ("the standby behind its takeover", 10 * SECOND, true),
        ("the standby's second start", 30 * SECOND, true),
    ];
    for (label, gap, standby) in starts {
        if standby && !site.standby {
            site.take_over().expect("the takeover's sequence");
        }
        site.time.as_mut().expect("a timeline").truth += gap;
        site.clock = Some(STEADY);
        let step = site.incarnate(READ, label, None);
        let Ended::Short(end) = step.ended else {
            panic!("{label}: the start did not end short of Live");
        };
        assert!(
            matches!(end.exit, Exit::Held { .. }),
            "{label}: {:?}",
            end.exit
        );
        let rows = firing(&end.entries);
        assert!(
            rows.iter().any(|(row, _)| *row == "load-refused-clock"),
            "{label}: {rows:?}"
        );
        println!(
            "ahead: {label}, {} s behind the tenure: {:?} {:?} {} {} rows {rows:?}",
            (site.time.as_ref().expect("a timeline").truth - wrote) / SECOND,
            exit_label(&end.exit),
            end.outcome,
            end.verdict,
            end.fell
        );
    }
    site.time.as_mut().expect("a timeline").truth = wrote + span + SECOND;
    site.clock = Some(STEADY);
    let opened = live(site.incarnate(READ, "the start behind the span", None));
    let served = written.iter().filter(|object| serves(&opened, **object));
    let late = opened.marks.iter().filter(|mark| mark.starts_with("LATE"));
    let (served, late) = (served.count(), late.count());
    assert!(served > 0 && late > 0, "{served} {late}");
    println!(
        "ahead: the start {} s behind the tenure opened, served {served} of {} objects of the tenure, {late} of them past their deadline by the survey",
        (span + SECOND) / SECOND,
        written.len()
    );
}

fn ahead_at_recovery(works: bool) -> (usize, usize, usize, [u64; 3]) {
    let mut site = Site::timed(13);
    site.clock = Some(STEADY);
    let first = live(site.incarnate(WORK, "the filling tenure", None));
    assert_eq!(first.exit, Exit::Stopped);
    let truth = site.time.as_ref().expect("a timeline").truth;
    let left = |object: &(u8, u64)| site.book.lives[object].dead.saturating_sub(truth);
    let written = filled(&site.book);
    let short: Vec<(u8, u64)> = (written.iter().copied())
        .filter(|object| left(object) > 5 * SECOND && left(object) < DAY / 2)
        .collect();
    let long: Vec<(u8, u64)> = (written.iter().copied())
        .filter(|object| left(object) > 2 * DAY)
        .collect();
    assert!(short.len() > 1 && long.len() > 1, "{short:?} {long:?}");
    site.clock = Some(HostClock {
        skew_ns: DAY as i64,
        ..STEADY
    });
    let tenure = match works {
        true => WORK,
        false => READ,
    };
    let tenure = Tenure {
        exact: true,
        ..tenure
    };
    let second = live(site.incarnate(tenure, "the host whose reading stands a day ahead", None));
    let gone = second.marks.iter().filter(|mark| mark.starts_with("GONE"));
    assert!(gone.count() >= short.len(), "{:?}", second.marks);
    assert_eq!(second.exit, Exit::Stopped);
    let publications = second.counts.publications;
    let gone = short.iter().filter(|object| !serves(&second, **object));
    let kept = long.iter().filter(|object| serves(&second, **object));
    assert_eq!((gone.count(), kept.count()), (short.len(), long.len()));
    let rows = firing(&second.entries);
    assert!(
        !rows
            .iter()
            .any(|(row, _)| row.contains("clock") || row.contains("load")),
        "{rows:?}"
    );
    let omitted = second
        .warm
        .as_ref()
        .expect("the load's report")
        .warm
        .omitted;
    site.clock = Some(STEADY);
    let step = site.incarnate(READ, "the honest start behind it", None);
    let (third, held) = match step.ended {
        Ended::Live(served) => (served, 0),
        Ended::Short(end) => {
            assert!(matches!(end.exit, Exit::Held { .. }), "{:?}", end.exit);
            let rows = firing(&end.entries);
            assert!(
                rows.iter().any(|(row, _)| *row == "load-refused-clock"),
                "{rows:?}"
            );
            site.time.as_mut().expect("a timeline").truth += DAY + SECOND;
            site.clock = Some(STEADY);
            (
                live(site.incarnate(READ, "the honest start a day on", None)),
                1,
            )
        }
        Ended::Unwound(text) => panic!("the honest start unwound: {text}"),
    };
    let back = short.iter().filter(|object| serves(&third, **object));
    let figures = [omitted, publications, held];
    (short.len(), long.len(), back.count(), figures)
}

#[test]
fn a_recovering_host_whose_reading_stands_ahead_leaves_live_objects_out_and_its_publication_makes_that_final()
 {
    for works in [false, true] {
        let (short, long, back, [omitted, publications, held]) = ahead_at_recovery(works);
        assert_eq!(
            held == 1,
            works,
            "the fills of the tenure a day ahead hold an honest start"
        );
        assert!(
            publications > 0,
            "the tenure a day ahead publishes: {publications}"
        );
        assert_eq!(back, 0, "behind a publication none returns");
        println!(
            "ahead at recovery, the tenure fills {works}: {short} objects with 5 s to half a day left and {long} with over two days; the load a day ahead omitted {omitted}, served none of the {short} and each of the {long}; its tenure published {publications} checkpoints; honest starts behind it held for the clock {held}; the honest start that opened served {back} of the {short}"
        );
    }
}

const CLOCK: (u64, u32) = (WIDTH_NS, RATE_PPB);

fn inside(seed: u64, idle: bool, rates: Rates) -> (Tally, u64) {
    let chain = timed_under(seed, (CLOCK, idle), rates, STEPS);
    assert!(chain.marks.is_empty(), "seed {seed}: {:?}", chain.marks);
    assert!(
        chain.stats.unwound.is_empty(),
        "seed {seed}: {:?}",
        chain.stats.unwound
    );
    assert_eq!(
        chain.starts, 1,
        "seed {seed}: the first honest start serves"
    );
    (chain.stats.counts.clock, chain.span.0)
}

#[test]
fn chains_inside_the_clock_contract_serve_no_object_past_its_deadline_and_cost_it_no_more_than_the_stated_life()
 {
    let mut sum = Tally::default();
    let mut aimed = 0;
    for idle in [false, true] {
        for seed in 1..=6 {
            let (tally, aims) = inside(seed, idle, CALM);
            sum.absorb(&tally);
            aimed += aims;
        }
    }
    assert!(
        sum.bound > 500 && sum.exact > 300 && sum.surveys[1] > 80 && aimed > 20,
        "{aimed} {sum:?}"
    );
    assert_eq!((sum.over, sum.late_gets), (0, 0), "{sum:?}");
    assert!(sum.fixed <= SECOND + 2 * WIDTH_NS + 3_000_000, "{sum:?}");
    let passed = sum.absent[Absent::LiveDeadlinePassed as usize];
    assert_eq!(sum.absent.iter().sum::<u64>(), passed, "{sum:?}");
    assert_eq!(passed, sum.expired_at_birth, "{sum:?}");
}

#[test]
fn chains_inside_the_clock_contract_hold_their_deadlines_under_the_storm_s_faults() {
    let mut sum = Tally::default();
    for seed in 1..=8 {
        sum.absorb(&inside(seed, false, HONEST).0);
    }
    assert!(sum.bound > 100, "{sum:?}");
    assert_eq!((sum.over, sum.late_gets), (0, 0), "{sum:?}");
}

#[test]
fn an_object_that_reads_expired_at_one_load_is_served_again_by_a_later_load_inside_its_deadline() {
    let mut sum = Tally::default();
    for seed in 1..=12 {
        sum.absorb(&inside(seed, true, CALM).0);
    }
    assert!(sum.expired_alive[0] > 0, "{sum:?}");
    assert!(
        sum.returned[0] >= 2 && sum.returned[1] < 2 * SECOND,
        "{sum:?}"
    );
}

fn late_under(planted: Option<Plant>) -> usize {
    let _planted = planted.map(plant);
    let late = |chain: &Chain| chain.marks.iter().any(|mark| mark.starts_with("LATE"));
    (1..=12)
        .map(|seed| timed_under(seed, (CLOCK, true), CALM, STEPS))
        .filter(late)
        .count()
}

#[test]
fn control_the_planted_defects_of_the_clock_path_are_marked_late() {
    assert_eq!(late_under(None), 0);
    let marked = [
        Plant::IgnoreRateBound,
        Plant::RederiveTtl,
        Plant::EarliestAtRecovery,
    ]
    .map(|planted| late_under(Some(planted)));
    println!(
        "chains of 12 marked LATE under the rate bound ignored, the lifetime derived again and the recovery from the earliest bound: {marked:?}"
    );
    assert!(
        marked[0] >= 3 && marked[1] == 12 && marked[2] >= 2,
        "{marked:?}"
    );
}
