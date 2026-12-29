use super::super::drive::Host;
use super::*;

#[test]
fn five_rates_settle_within_a_range_of_twenty_and_a_line_of_ten_percent() {
    assert!(
        settled(&[1000, 1100, 900, 1000, 1000]),
        "a range of 20 percent"
    );
    assert!(
        !settled(&[1000, 1105, 895, 1000, 1000]),
        "a range of 21 percent"
    );
    assert!(
        settled(&[1900, 1950, 2000, 2050, 2100]),
        "a line that moves by 10 percent"
    );
    assert!(
        !settled(&[1890, 1945, 2000, 2055, 2110]),
        "a line that rises by 11 percent"
    );
    assert!(
        !settled(&[2110, 2055, 2000, 1945, 1890]),
        "a line that falls by 11 percent"
    );
}

fn walked(
    runs_least: usize,
    end_s: impl Fn(u64) -> u64,
    rates: impl Fn(u64) -> Vec<u64>,
) -> (bool, usize) {
    let (mut run, mut runs) = (0, Vec::new());
    let limits = Limits {
        runs_least,
        most: Duration::from_secs(5_400),
    };
    let settled = overwritten(limits, &mut runs, || {
        run += 1;
        Ok::<_, ()>(Overwrite {
            start: Duration::from_secs(end_s(run - 1)),
            end: Duration::from_secs(end_s(run)),
            rates: rates(run),
        })
    });
    (settled.expect("a made run refuses nothing"), runs.len())
}

#[test]
fn settled_overwrites_end_at_their_least_count_of_runs_and_no_sooner() {
    let own = Host::own().overwrites;
    assert_eq!(own.runs_least as u64 * OVERWRITE_S, 1_800);
    assert_eq!(own.most.as_secs(), 5_400);
    assert_eq!(
        walked(own.runs_least, |run| run * 80, |_| vec![1000]),
        (true, 24)
    );
    assert_eq!(walked(5, |run| run * 75, |_| vec![1000]), (true, 5));
    let late = |run| vec![if run < 4 { 2000 } else { 1000 }];
    assert_eq!(walked(5, |run| run * 75, late), (true, 8));
}

#[test]
fn overwrites_that_settle_behind_ninety_minutes_have_not_settled() {
    let from = |first: u64| move |run: u64| vec![1000 + first.saturating_sub(run) % 2 * 1000];
    assert_eq!(walked(24, |run| run * 75, from(68)), (true, 72));
    let late = |run| run * 75 + run / 72;
    assert_eq!(walked(24, late, from(68)), (false, 72));
    assert_eq!(walked(24, |run| run * 76, from(67)), (true, 71));
    assert_eq!(walked(24, |run| run * 76, from(68)), (false, 71));
}

#[test]
fn overwrites_that_leave_one_drive_unsettled_end_at_ninety_minutes() {
    let swings = |run: u64| 1000 + run % 2 * 500;
    assert_eq!(
        walked(24, |run| run * 75, |run| vec![1000, swings(run)]),
        (false, 72)
    );
    assert_eq!(
        walked(24, |run| run * 75, |run| vec![swings(run), 1000]),
        (false, 72)
    );
}
