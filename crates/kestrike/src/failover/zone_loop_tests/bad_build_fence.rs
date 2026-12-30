use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Soon,
    Never,
    After(usize),
}

#[derive(Debug, Clone, Copy)]
struct Row {
    cap: u32,
    back: bool,
    at: usize,
    nominated: Option<usize>,
    ages: bool,
    takes: Takes,
    lingers: Option<usize>,
    last: bool,
    ends: Option<usize>,
    says: bool,
    second: Option<[u16; 2]>,
    resumes: usize,
    ticks: usize,
}

const FOR_GOOD: usize = usize::MAX;

fn clear() {
    NOMINATES.with(|held| held.borrow_mut().clear());
    NO_TAKE.with(|held| held.borrow_mut().clear());
    LINGERS.set(false);
    SAYS_SERVING.set(false);
    crate::failover::rollout::gate::WHY.with(|why| why.borrow_mut().clear());
    crate::failover::rollout::gate::FENCED.with(|fenced| fenced.borrow_mut().clear());
    crate::failover::zone_loop::deploy::WITHHELD.with(|withheld| withheld.borrow_mut().clear());
}

fn off_target(day: &Day, target: [u8; 32]) -> usize {
    let digests = day.cell.fixture.digests.values();
    digests.filter(|digest| **digest != target).count()
}

fn pick(day: &Day, target: [u8; 32], last: bool) -> Option<ShardRecord> {
    let color = day.installed.as_ref().map(|(_, color)| color.0)?;
    let flying: BTreeSet<u64> = (day.cell.zone.gate())
        .map(|gate| gate.unreleased().map(|action| action.host.get()).collect())
        .unwrap_or_default();
    let records = day.records();
    let wanted = |record: &&ShardRecord| {
        let owner = record.owner.get();
        (owner % 2) as u16 == color
            && day.cell.fixture.digests[&owner] != target
            && !flying.contains(&owner)
            && record.standby.is_some_and(|named| named != record.owner)
    };
    let first = records.iter().find(wanted).copied()?;
    if !last {
        return Some(first);
    }
    let of_host = records.iter().filter(wanted);
    of_host
        .filter(|record| record.owner == first.owner)
        .last()
        .copied()
}

fn facts(day: &Day, picked: &ShardRecord) -> String {
    let number = picked.shard.get();
    let record = day.cell.shard(number);
    let volume = day.cell.volume(number);
    let was = picked.owner;
    let listed = day.attached(number, was);
    let stage = day.processes[&number].stage;
    let serves = matches!(stage, Stage::Serving { .. });
    let row = ROWS.with(|rows| rows.borrow().get(&number).copied());
    format!(
        "owner_now={} standby_now={:?} attempts={} ended={} marked={} listed={} serves={} row={row:?}",
        record.owner.get(),
        record.standby.map(Host::get),
        record.attempts,
        volume.ended(was),
        marked(&volume, was),
        listed,
        serves
    )
}

fn abandon_all(day: &mut Day) -> (usize, usize) {
    let unreleased = day.cell.zone.unreleased().unwrap_or_default();
    let mut proved = 0;
    for action in &unreleased {
        let (at, _, attempts) = action.shard;
        let record = day.cell.shard(at.get());
        let serves = matches!(day.processes[&at.get()].stage, Stage::Serving { .. });
        let moved = record.owner != action.host;
        let later = record.attempts > attempts && serves;
        proved += usize::from(moved || later);
        let command = Command::Abandon { id: action.id };
        day.cell.zone.command(command).unwrap();
    }
    (unreleased.len(), proved)
}

fn second(day: &mut Day, target: [u8; 32], order: [u16; 2]) -> String {
    let release = Release {
        id: 3,
        target,
        ..release(&order)
    };
    day.left = release.colors.iter().map(|color| color.0).collect();
    let first = day.left.pop_front().unwrap();
    let until_us = day.cell.now_us.saturating_add(LIFE_US);
    let color = Color(first);
    day.pending = Some((release.clone(), color));
    let authorization = Authorization {
        wave: Wave { zone: ZONE, color },
        target,
        until_us,
    };
    let order = Order::of(PHASE_S, 0);
    let command = match target {
        OLD => Command::Rollback {
            release,
            authorization,
            order,
        },
        _ => Command::Start {
            release,
            authorization,
            order,
        },
    };
    let command = at(day.order(), command);
    let sent = day.cell.zone.command(command);
    if sent.is_err() {
        day.pending = None;
    }
    format!("{sent:?}")
}

fn play(name: &str, row: Row) -> (Option<State>, usize, usize) {
    clear();
    let cell = standing_of(24, 2);
    let mut day = Day::over(cell, false, Fault::Sound).opened_under(row.cap);
    let target = if row.back { OLD } else { NEW };
    if row.back {
        let end = wave(&mut day, &[1, 0], 360);
        assert_eq!(end, End::Done, "{name}: the forward wave");
        day.plan(Release {
            id: 2,
            target: OLD,
            ..release(&[1, 0])
        });
    } else {
        day.plan(release(&[1, 0]));
    }
    SAYS_SERVING.set(row.says);
    let mut picked: Option<ShardRecord> = None;
    let mut pairs: Vec<String> = Vec::new();
    let mut last: Option<(State, Option<Reason>)> = None;
    let (mut done_at, mut alarm_first, mut alarm_ticks) = (None, None, 0usize);
    let (mut halts, mut resumes, mut abandons) = (Vec::new(), 0usize, (0usize, 0usize));
    let (mut last_step, mut restarts) = (0usize, day.restarts);
    let mut seen: Vec<String> = Vec::new();
    let (mut out_most, mut out_ticks) = (0usize, 0usize);
    let (mut second_at, mut second_said) = (None, String::new());
    for at in 0..row.ticks {
        if let Some(ticks) = row.ends.filter(|_| at == row.at) {
            picked = pick(&day, target, row.last);
            if let Some(record) = picked {
                let number = record.shard.get();
                let now_us = day.cell.now_us;
                day.dark.insert(number);
                day.show(number, now_us, View::Nothing);
                let process = day.processes.get_mut(&number).unwrap();
                (process.starts, process.turned) = (0, false);
                process.stage = Stage::Down {
                    until_us: now_us + ticks as u64 * 10 * S,
                };
            }
        }
        if let Some(nominated) = row.nominated.filter(|_| at == row.at) {
            LINGERS.set(row.lingers.is_some());
            picked = pick(&day, target, row.last);
            if let Some(record) = picked {
                let number = record.shard.get();
                let from_us = day.cell.now_us;
                let until_us = match nominated {
                    FOR_GOOD => u64::MAX,
                    ticks => from_us + ticks as u64 * 10 * S,
                };
                let named = (from_us, until_us, row.ages, record.owner.get());
                NOMINATES.with(|held| held.borrow_mut().insert(number, named));
                let not_before_us = match row.takes {
                    Takes::Soon => 0,
                    Takes::Never => u64::MAX,
                    Takes::After(ticks) => from_us + ticks as u64 * 10 * S,
                };
                NO_TAKE.with(|held| held.borrow_mut().insert(number, not_before_us));
            }
        }
        if row
            .lingers
            .is_some_and(|ticks| ticks != FOR_GOOD && at == row.at + ticks)
        {
            LINGERS.set(false);
            day.cell.fixture.world.faults.detach.clear();
        }
        let due = alarm_first.is_some_and(|first| at >= first + 5);
        if let Some(order) = row.second.filter(|_| due && second_at.is_none()) {
            second_said = second(&mut day, target, order);
            second_at = Some(at);
        }
        let read = day.tick();
        let pair = (read.state, read.reason);
        if last != Some(pair) {
            pairs.push(format!("{at}:{:?}/{:?}", read.state, read.reason));
            last = Some(pair);
        }
        if read.admitted > 0 || restarts != day.restarts {
            last_step = at;
            restarts = day.restarts;
        }
        let raised = (day.cell.zone.deployed()).is_some_and(|outcome| outcome.hold_alarm);
        if raised {
            alarm_first.get_or_insert(at);
            alarm_ticks += 1;
        }
        let out = unserved(&day);
        out_most = out_most.max(out);
        out_ticks += usize::from(out > 0 && at >= row.at);
        if let Some(record) = picked {
            let told = facts(&day, &record);
            if seen.last().is_none_or(|last| !last.ends_with(&told)) {
                seen.push(format!("{at}:{told}"));
            }
        }
        let lapsed = pair == (State::Held, Some(Reason::Authorization));
        match read.state {
            State::Halted => {
                let reason = read.reason.unwrap();
                halts.push(format!("{at}:{reason:?}"));
                if resumes >= row.resumes {
                    break;
                }
                if reason == Reason::ProgressUnverified {
                    let (all, proved) = abandon_all(&mut day);
                    abandons = (abandons.0 + all, abandons.1 + proved);
                }
                resumes += 1;
                let order = day.order();
                day.cell.zone.command(Command::Resume { order }).unwrap();
            }
            State::Done if !day.next_color() => {
                done_at = Some(at);
                break;
            }
            State::Held if lapsed => day.renew(),
            _ => {}
        }
    }
    for _ in 0..30 {
        day.tick();
    }
    let rel = |at: Option<usize>| at.map(|at| at as i64 - row.at as i64);
    let of = picked.map(|record| (record.owner.get(), record.shard.get()));
    let why = crate::failover::rollout::gate::WHY
        .with(|why| of.and_then(|of| why.borrow().get(&of).cloned()));
    let withheld = crate::failover::zone_loop::deploy::WITHHELD
        .with(|withheld| of.and_then(|of| withheld.borrow().get(&of).copied()));
    let fenced = crate::failover::rollout::gate::FENCED.with(|fenced| {
        let fenced = fenced.borrow();
        let sums = fenced.values();
        sums.fold((0u64, 0u64), |sums, row| (sums.0 + row.2, sums.1 + row.3))
    });
    let abandoned = (day.cell.zone.gate()).map_or(0, |gate| gate.abandoned().count());
    println!(
        "FROW name={name} cap={} dir={} nominated={:?} ages={} takes={:?} lingers={:?} last={} ends={:?} says_serving={} second={:?} second_at={:?} second_said={second_said} | pick={of:?} standby={:?} | end={} done_at={:?} last_step={} alarm_first={:?} alarm_ticks={alarm_ticks} off_target={} out={} out_most={out_most} out_ticks={out_ticks} taken={} restarts={} halts={halts:?} resumes={resumes} abandons={} abandons_with_a_proof={} abandoned_rows={abandoned} | fenced_refusals={} with_a_usable_own_entry={} why={why:?} withheld={withheld:?}",
        row.cap,
        if row.back { "rollback" } else { "start" },
        row.nominated,
        row.ages,
        row.takes,
        row.lingers,
        row.last,
        row.ends,
        row.says,
        row.second,
        rel(second_at),
        picked.and_then(|record| record.standby.map(Host::get)),
        pairs.last().cloned().unwrap_or_default(),
        rel(done_at),
        last_step as i64 - row.at as i64,
        rel(alarm_first),
        off_target(&day, target),
        unserved(&day),
        day.taken,
        day.restarts,
        abandons.0,
        abandons.1,
        fenced.0,
        fenced.1,
    );
    println!("FPAIRS name={name} {pairs:?}");
    println!("FSEEN name={name} {seen:?}");
    let read = (
        last.map(|pair| pair.0),
        off_target(&day, target),
        unserved(&day),
    );
    clear();
    read
}

fn base(cap: u32, back: bool) -> Row {
    Row {
        cap,
        back,
        at: if back { 5 } else { 12 },
        nominated: None,
        ages: false,
        takes: Takes::Soon,
        lingers: None,
        last: false,
        ends: None,
        says: false,
        second: None,
        resumes: 4,
        ticks: 900,
    }
}

fn rows(cap: u32, back: bool) {
    let base = base(cap, back);
    let good = Some(FOR_GOOD);
    let mut list: Vec<(String, Row)> = vec![("control-no-nomination".into(), base)];
    for ticks in [1, 4, 40] {
        let row = Row {
            ends: Some(ticks),
            ..base
        };
        list.push((
            format!("an-owner-ends-by-itself-and-is-back-in-{ticks}-ticks"),
            row,
        ));
    }
    for says in [false, true] {
        let owner = if says {
            "an-owner-that-says-serving"
        } else {
            "an-owner-that-withdraws"
        };
        let fresh = Row {
            nominated: good,
            says,
            ..base
        };
        let refused = Row {
            takes: Takes::Never,
            ..fresh
        };
        let lingers = Row {
            lingers: good,
            ..fresh
        };
        let mut push = |name: &str, row: Row| list.push((format!("{owner}-{name}"), row));
        push("taken-on-the-mark", fresh);
        push("takeover-refused-for-good", refused);
        let later = Row {
            takes: Takes::After(150),
            ..fresh
        };
        push("takeover-refused-150-ticks-then-taken", later);
        push("detach-never-lands", lingers);
        for ticks in [60, 300, 700] {
            let late = Row {
                lingers: Some(ticks),
                ticks: 1300,
                ..fresh
            };
            push(&format!("detach-lands-{ticks}-ticks-late"), late);
        }
        let last = Row {
            last: true,
            ..refused
        };
        push("the-host-s-last-shard-takeover-refused-for-good", last);
        let last = Row {
            last: true,
            ..lingers
        };
        push("the-host-s-last-shard-detach-never-lands", last);
        let other = Row {
            second: Some([0, 1]),
            ticks: 1500,
            ..lingers
        };
        push(
            "detach-never-lands-and-a-new-id-with-the-other-color-first",
            other,
        );
        let other = Row {
            second: Some([0, 1]),
            ticks: 1500,
            ..refused
        };
        push(
            "takeover-refused-for-good-and-a-new-id-with-the-other-color-first",
            other,
        );
        let same = Row {
            second: Some([1, 0]),
            ticks: 1500,
            ..fresh
        };
        push("taken-on-the-mark-and-a-new-id-in-the-same-order", same);
        let same = Row {
            lingers: Some(60),
            second: Some([1, 0]),
            ticks: 1500,
            ..fresh
        };
        push(
            "detach-lands-60-ticks-late-and-a-new-id-in-the-same-order",
            same,
        );
    }
    let aged = Row {
        nominated: good,
        ages: true,
        takes: Takes::Never,
        ..base
    };
    list.push((
        "one-attempt-that-ages-takeover-refused-for-good".into(),
        aged,
    ));
    let aged = Row {
        lingers: good,
        takes: Takes::Soon,
        ..aged
    };
    list.push(("one-attempt-that-ages-detach-never-lands".into(), aged));
    let short = Row {
        nominated: Some(5),
        takes: Takes::Never,
        ..base
    };
    list.push(("fresh-for-5-ticks-takeover-refused-for-good".into(), short));
    let short = Row {
        lingers: good,
        takes: Takes::Soon,
        ..short
    };
    list.push(("fresh-for-5-ticks-detach-never-lands".into(), short));
    let once = Row {
        nominated: Some(1),
        ..base
    };
    list.push(("fresh-for-1-tick-taken-on-the-mark".into(), once));
    for (name, row) in list {
        let _ = play(&name, row);
    }
}

#[test]
fn fence_rows_behind_a_start_cap_1() {
    rows(1, false);
}

#[test]
fn fence_rows_behind_a_start_cap_3() {
    rows(3, false);
}

#[test]
fn fence_rows_behind_a_rollback_cap_1() {
    rows(1, true);
}

#[test]
fn fence_rows_behind_a_rollback_cap_3() {
    rows(3, true);
}

fn ended_attach(lingers: Option<usize>, second: Option<[u16; 2]>) -> (Option<State>, usize, usize) {
    let row = Row {
        nominated: Some(FOR_GOOD),
        lingers,
        second,
        ticks: 1500,
        ..base(1, true)
    };
    play("the-case", row)
}

#[test]
fn a_rollback_returns_every_host_behind_an_ended_attach_whose_detach_never_lands() {
    let read = ended_attach(Some(FOR_GOOD), None);
    assert_eq!(
        read,
        (Some(State::Done), 0, 0),
        "the gate's state, the hosts off the rollback's target and the shards out, 1500 ticks behind a \
         nomination whose detach never lands, at a host cap of 1"
    );
}

#[test]
fn control_a_rollback_returns_every_host_once_the_detach_lands_and_a_new_id_follows_the_takeover() {
    let read = ended_attach(Some(60), Some([1, 0]));
    assert_eq!(read, (Some(State::Done), 0, 0));
}
