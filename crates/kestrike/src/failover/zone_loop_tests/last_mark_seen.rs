//! A volume listing identifies a host whose takeover mark commits after the survey reads the volume.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sighted {
    Survey,
    DiscardedSurvey,
    Steps,
    FirstStepAlone,
    StepsBesideAFailedWriteBack,
    SurveyBesideAnUnreadReceipt { restarts: bool },
}

impl Set {
    fn surveyed(&mut self) -> Survey {
        let entries = nominating(&self.cell, self.standby);
        self.cell.survey_of(entries)
    }

    fn parks_release_of(&mut self, first: Host, last: Host) {
        let mut survey = self.surveyed();
        let steps = &mut survey.edit().plan.steps;
        assert!(steps.contains(&releases(first)) && steps.contains(&releases(last)));
        steps.retain(|step| *step != releases(last));
        self.cell.fault_next(Arm::Hold);
        self.cell.actuate(&survey);
        self.cell.after_actuate();
        let parked: Vec<Key> = {
            let store = self.cell.store().0.borrow();
            store.parked().iter().map(|(key, _)| *key).collect()
        };
        assert_eq!(parked, [Key::Volume(volume(1))]);
    }

    fn lands(&self, first: Host) {
        assert_eq!(self.cell.store().release().len(), 1);
        assert!(
            self.cell.volume(1).fenced(first),
            "the parked write is lost"
        );
    }
}

#[test]
fn a_host_marked_behind_the_survey_holds_the_last_write_for_a_settle_time_from_each_sighting() {
    let each = [
        Sighted::Survey,
        Sighted::DiscardedSurvey,
        Sighted::Steps,
        Sighted::FirstStepAlone,
        Sighted::StepsBesideAFailedWriteBack,
        Sighted::SurveyBesideAnUnreadReceipt { restarts: false },
        Sighted::SurveyBesideAnUnreadReceipt { restarts: true },
    ];
    for (paired, owner_first) in ORDERS {
        for sighted in each {
            let name = format!("paired {paired}, owner first {owner_first}, {sighted:?}");
            let mut set = Set::both_due(paired);
            let (first, last) = set.order(owner_first);
            let config = set.cell.bounds.config();
            let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
            set.parks_release_of(first, last);

            let from = set.cell.now_us;
            let outcomes = set.sights(first, last, sighted);
            assert!(!set.cell.volume(1).fenced(last), "{name}: the last write");
            if sighted != Sighted::DiscardedSurvey && set.cell.volume(1).marked(first).is_some() {
                let alarms = outcomes
                    .iter()
                    .filter(|of| alarmed(first, Reason::Fence)(of));
                assert_eq!(alarms.count(), 1, "{name}: {outcomes:?}");
            }
            let standby = Some(set.standby);
            let seen = run(&mut set.cell, standby, TICKS, |cell| {
                cell.volume(1).fenced(last)
            });
            assert!(set.complete(), "{name}");
            let at = seen.last().unwrap().0;
            let again = sighted == Sighted::SurveyBesideAnUnreadReceipt { restarts: true };
            let waits = if again { 2 } else { 1 };
            let due = from + waits * (tick_us + settle_us);
            assert_eq!(at, due, "{name}: seen at {from}");
            let verdicts = release_verdicts(&seen, last, from);
            let (landed, waits) = verdicts.split_last().unwrap();
            assert_eq!(*landed, Verdict::Advance, "{name}");
            let settles = |verdict: &Verdict| {
                let waits = [
                    Verdict::Wait(Reason::Settling),
                    Verdict::Alarm(Reason::Fence),
                ];
                waits.contains(verdict)
            };
            assert!(waits.iter().all(settles), "{name}: {waits:?}");
            set.cell.clean();
        }
    }
}

impl Set {
    fn sights(&mut self, first: Host, last: Host, sighted: Sighted) -> Vec<Outcome> {
        let receipt = matches!(sighted, Sighted::SurveyBesideAnUnreadReceipt { .. });
        if receipt || matches!(sighted, Sighted::Survey | Sighted::DiscardedSurvey) {
            list(&mut self.cell, first);
        }
        if sighted == (Sighted::SurveyBesideAnUnreadReceipt { restarts: true }) {
            self.cell.restart();
        }
        let unread = receipt.then_some(Key::Replacement(shard(1)));
        self.cell.faults.borrow_mut().unread = unread;
        let mut survey = self.surveyed();
        self.cell.faults.borrow_mut().unread = None;
        self.lands(first);
        match sighted {
            Sighted::Survey | Sighted::SurveyBesideAnUnreadReceipt { .. } => {}
            Sighted::DiscardedSurvey => {
                unlist(&mut self.cell, first);
                self.cell.after_actuate();
                survey = self.surveyed();
            }
            Sighted::Steps => list(&mut self.cell, first),
            Sighted::FirstStepAlone => {
                let steps = &mut survey.edit().plan.steps;
                steps.sort_by_key(|step| *step != releases(last));
                let clean = attachments(&mut self.cell).clone();
                let mut rows = clean.clone();
                rows.push(row(first));
                let answers = &mut self.cell.fixture.world.faults.answers;
                answers.insert(volume(1), [Ok(rows), Ok(clean)].into());
            }
            Sighted::StepsBesideAFailedWriteBack => {
                list(&mut self.cell, first);
                self.cell.fault_next(Arm::Timeout { commit: false });
            }
        }
        let outcomes = self.cell.actuate(&survey);
        self.cell.after_actuate();
        unlist(&mut self.cell, first);
        outcomes
    }
}

#[test]
fn a_former_standby_marked_and_listed_on_a_tick_with_no_records_holds_the_gone_write_back() {
    for beside_the_standby in [false, true] {
        let name = format!("listed beside the present standby {beside_the_standby}");
        let (mut cell, former) = fenced_cell();
        let heir = cell.shard(1).standby.unwrap();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        cell.drops = false;
        cell.unenrolled.push(third.get());
        plant_volume(&cell, 1, |held| {
            held.pairs.retain(|pair| pair.host != third)
        });
        cell.drain(third);
        let seq = cell.volume(1).latest_entry(third).unwrap().0;
        let kept = (shard(1), volume(1), seq);
        cell.run_until(TICKS, |cell| cell.zone.clean.contains_key(&kept));
        plant_shard(&cell, |record| {
            (record.owner, record.standby) = (heir, Some(former));
            record.attempts += 1;
        });
        for _ in 0..TICKS {
            if cell.volume(1).fenced(heir) {
                break;
            }
            let mut survey = cell.survey_of(nominating(&cell, former));
            (survey.edit().plan.steps).retain(|step| *step != releases(third));
            cell.actuate(&survey);
            cell.after_actuate();
        }
        assert!(cell.volume(1).marked(heir).is_some(), "{name}");
        assert!(!cell.volume(1).fenced(third), "{name}");
        assert!(cell.zone.clean.contains_key(&kept), "{name}: no listing");

        let from = cell.now_us;
        let clean = attachments(&mut cell).clone();
        *attachments(&mut cell) = vec![row(heir)];
        if beside_the_standby {
            list(&mut cell, former);
        }
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
        nominated_tick(&mut cell, former, FRESH_US);
        cell.faults.borrow_mut().unread = None;
        *attachments(&mut cell) = clean;
        let seen = run(&mut cell, Some(former), TICKS, |cell| {
            cell.volume(1).fenced(third)
        });
        assert_eq!(cell.volume(1).fenced_beside(former), Ok(()), "{name}");
        let config = cell.bounds.config();
        let due = from + config.tick_us + config.detach_settle_us;
        assert_eq!(seen.last().unwrap().0, due, "{name}: listed at {from}");
        cell.clean();
    }
}

#[test]
fn a_start_owes_no_write_back_for_a_shard_that_the_directory_omits_until_it_lists_the_shard() {
    use crate::failover::zone_loop::tests::loss::reads;
    use crate::failover::zone_loop::tests::replace::{list_shard_1, tagged_volume};
    let (mut set, ..) = Set::due(true, true);
    tagged_volume(&mut set.cell, "vol-0e", Some(set.owner));
    list_shard_1(&mut set.cell, false);
    set.cell.restart();
    let (from, before) = (
        volume_commits(&set.cell),
        reads(&set.cell.fixture.world).len(),
    );
    for _ in 0..3 {
        set.cell.tick();
    }
    let read = reads(&set.cell.fixture.world).split_off(before);
    for key in [Key::Shard(shard(1)), Key::Volume(volume(1))] {
        assert!(read.contains(&key), "{key:?} went unread: {read:?}");
    }
    assert_eq!(volume_commits(&set.cell), from, "an omitted shard");
    list_shard_1(&mut set.cell, true);
    let mut survey = set.surveyed();
    survey.edit().plan.steps.clear();
    set.cell.actuate(&survey);
    assert_eq!(volume_commits(&set.cell), from + 1, "a listed shard");
}

#[test]
fn a_host_marked_and_listed_again_in_one_call_alarms_there_and_holds_the_other_s_last_write() {
    let mut set = Set::both_due(true);
    let (first, last) = set.order(true);
    let config = set.cell.bounds.config();
    let due = set.cell.now_us + config.tick_us + config.detach_settle_us;
    let clean = attachments(&mut set.cell).clone();
    let mut rows = clean.clone();
    rows.push(row(first));
    let answers = &mut set.cell.fixture.world.faults.answers;
    answers.insert(volume(1), [Ok(clean.clone()), Ok(clean), Ok(rows)].into());
    let outcomes = set.tick();
    let left = &set.cell.fixture.world.faults.answers[&volume(1)];
    assert!(left.is_empty(), "{outcomes:?}");
    let fenced = [first, last].map(|host| set.cell.volume(1).fenced(host));
    assert_eq!(fenced, [true, false], "{outcomes:?}");
    let alarms = outcomes
        .iter()
        .filter(|of| alarmed(first, Reason::Fence)(of));
    assert_eq!(alarms.count(), 1, "{outcomes:?}");
    let seen = run(&mut set.cell, Some(set.standby), TICKS, |cell| {
        cell.volume(1).fenced(last)
    });
    assert_eq!(seen.last().unwrap().0, due);
    assert!(set.complete());
    set.cell.clean();
}
