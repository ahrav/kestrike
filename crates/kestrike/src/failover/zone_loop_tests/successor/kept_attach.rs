use super::*;

const TICKS: usize = 40;

struct Second {
    first: Host,
    second: Host,
    third: Option<(usize, Host)>,
    ends: Vec<(usize, Host)>,
    row: (ShardState, Option<Blocker>),
    live: usize,
}

fn second_stop(hosts: u64) -> Second {
    let (mut cell, first, second) = succeeding(hosts);
    cell.run_until(10, |cell| cell.shard(1).standby == Some(second));
    assert_eq!(cell.shard(1).standby, Some(second));
    assert_eq!(cell.volume(1).live_hosts().count(), 3);
    cell.fixture.stopped.insert((second.get(), 1));
    let (mut third, mut ends) = (None, Vec::new());
    let mut row = PROTECTED;
    for at in 0..TICKS {
        let (survey, named, _) = tick(&mut cell);
        let steps = kinds(&survey);
        let ended = steps.iter().filter(|step| step.0 == "end");
        ends.extend(ended.map(|step| (at, step.1)));
        row = state_of(survey.plan(), 1);
        if let Some(named) = named.filter(|&named| named != second) {
            third = Some((at, named));
            break;
        }
    }
    let live = cell.volume(1).live_hosts().count();
    println!(
        "== {hosts} hosts: the first standby {} and its successor {} run no process; another standby (tick, host) {third:?}; ends {ends:?}; the last row {row:?}; live attaches {live}",
        first.get(),
        second.get(),
    );
    Second {
        first,
        second,
        third,
        ends,
        row,
        live,
    }
}

#[test]
fn a_second_silent_standby_on_a_full_volume_gets_a_successor_where_a_host_is_free() {
    for hosts in [9, 12] {
        let told = second_stop(hosts);
        let (at, third) = told.third.unwrap_or_else(|| {
            panic!(
                "{hosts} hosts: shard 1 has no other standby {TICKS} ticks behind its second standby's stop; the row reads {:?} on a volume with {} live attaches",
                told.row, told.live
            )
        });
        assert!(third != told.first && third != told.second, "{hosts}");
        assert_eq!(told.ends, [(10, told.first)], "{hosts}");
        assert_eq!((at, told.live), (14, 3), "{hosts}");
    }
}

#[test]
fn a_second_silent_standby_keeps_its_name_where_no_third_host_may_stand_by() {
    let told = second_stop(6);
    assert_eq!((told.third, told.ends), (None, Vec::new()));
    let silent = (ShardState::StandbySilent, Some(Blocker::StandbySilent));
    assert_eq!((told.row, told.live), (silent, 3));
}
