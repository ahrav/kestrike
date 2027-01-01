use super::*;

/// The rounds within which the census drops the slot, the round of the second settled omission in a row first.
const LEAVES: usize = 3;

/// What a round does with the release of the shard's census entry that its survey plans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Release {
    /// The round actuates the plan as the survey made it.
    Planned,
    /// Each round ahead of the second settled omission in a row takes the release out of the plan it actuates.
    Held,
}

/// The exit under HOLD-UNDER-NAMED-SHARD behind its gone mark, in the scene of the relisted slot's cases: shard 1's
/// census slot stands on its candidate at a target the record left, the record names no standby, the candidate
/// reads lost, its entry of volume 1 reads gone behind one detach request, and the volume's listing shows the
/// entry's instance again.
struct Exit {
    cell: Cell,
    candidate: Host,
    reserved: Entry,
    /// The step each round takes out of its plan.
    held: Option<Step>,
    /// The time of the scene's end, at which the first round's survey stands.
    scene_us: u64,
    /// How far behind `scene_us` the first survey stood whose round left the census without the slot.
    left_us: Option<u64>,
}

impl Exit {
    fn relisted() -> Self {
        let (cell, candidate, reserved) = relisted_behind_the_gone_mark();
        let scene_us = cell.now_us;
        Self {
            cell,
            candidate,
            reserved,
            held: None,
            scene_us,
            left_us: None,
        }
    }

    /// One round at the cell's time: the survey, the actuation of its plan without the held step, and the rest of
    /// the round, which moves the clock one tick.
    fn round(&mut self) -> (Survey, Vec<Outcome>) {
        let at = self.cell.now_us;
        let mut survey = self.cell.survey();
        if let Some(held) = self.held {
            survey.edit().plan.steps.retain(|step| *step != held);
        }
        let outcomes = self.cell.actuate(&survey);
        self.cell.after_actuate();
        if slot(&self.cell, 1).is_none() {
            self.left_us.get_or_insert(at - self.scene_us);
        }
        (survey, outcomes)
    }

    /// Whether `survey`'s listing of volume 1 shows the candidate's instance.
    fn sighted(&self, survey: &Survey) -> bool {
        let view = survey.observation().zone.as_ref().unwrap();
        let shown = instance(self.candidate.get());
        let listing = view.listing(volume(1)).unwrap();
        listing.iter().any(|id| id == shown.as_str())
    }

    /// The rounds up to the one whose survey stands at `at_us`. Each survey's listing of volume 1 omits the
    /// candidate's instance.
    fn omitted_through(&mut self, at_us: u64) {
        while self.cell.now_us <= at_us {
            let at = self.cell.now_us;
            let (survey, _) = self.round();
            assert!(
                !self.sighted(&survey),
                "the survey at {at} us lists the instance"
            );
        }
    }

    /// Gives the next survey a zone listing whose row of volume 1 shows the candidate's instance. The volume's own
    /// listing, which a detach step reads, omits it as before.
    fn sight(&mut self) {
        let shown = instance(self.candidate.get()).as_str().to_owned();
        let world = &mut self.cell.fixture.world;
        let mut rows = world.volumes.clone();
        let row = rows.iter_mut().find(|row| row.volume == volume(1));
        row.unwrap().attachments.push(shown);
        world.faults.surveys.push_back(rows);
    }

    fn requests(&self) -> usize {
        detach_requests(&self.cell, 1, self.candidate)
    }

    /// The census lists the shard's slot on the candidate, as an outside reader of the store finds it. The first
    /// round requests the detach, so a slot that left did so that far behind the request.
    #[track_caller]
    fn stands(&self, step: &str) {
        assert_eq!(
            slot(&self.cell, 1),
            Some(self.reserved),
            "{step}: the census lists no slot of the shard on the candidate; the slot left at the survey {:?} us \
             behind the detach request",
            self.left_us
        );
    }
}

/// The history of the exit's slot behind the gone mark, in five steps, each of which reads the census.
///
/// A settled omission is the gone mark's (RELEASE-SETTLED in `zone_loop::reclaim`): a whole survey listing of the
/// volume that omits the instance, `detach_settle_us` or more behind the return of the loop's last detach request
/// for it, which the loop reads at the first survey behind the call (REQUEST-RETURNED in `zone_loop::actuate`).
/// The second of a pair stands `detach_settle_us` or more behind the first, whose time is its own survey's or,
/// as the gone mark's kept listing takes it, the next survey's. A sighting is a survey whose listing row of the
/// volume shows the instance (SIGHTING-RESETS). The times below hold each step on both readings of the first
/// omission's time:
///
/// 1. The loop requests the detach of the gone entry's instance, and the call returns.
/// 2. The first survey `detach_settle_us` behind the return omits the instance: one settled omission.
/// 3. One tick ahead of the survey that would be the second settled omission, a survey sights the instance.
/// 4. The next survey omits it: the second settled omission of a count that no sighting set back, and the first
///    of the count behind the sighting.
/// 5. The survey `detach_settle_us` and one tick behind that one omits it: the second settled omission in a row.
///
/// The slot stands behind each of the steps 1 to 4 and has left within [`LEAVES`] rounds of step 5. The history
/// holds one detach request behind the gone mark, so the return of step 1 is the last one throughout.
fn history(release: Release) {
    let mut exit = Exit::relisted();
    let config = exit.cell.bounds.config();
    let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
    let detach = detach_of(exit.candidate);
    exit.held = (release == Release::Held).then_some(release_of(exit.reserved));

    let requested_us = exit.scene_us;
    let (_, outcomes) = exit.round();
    assert_eq!(
        ran(&outcomes, detach),
        Some((Verdict::Advance, Some(Reclaim::DetachRequested))),
        "the loop requests the detach of the gone entry's instance"
    );
    assert_eq!(exit.requests(), 2);
    let returned_us = exit.cell.now_us;
    assert_eq!(returned_us - requested_us, tick_us, "a round is one tick");
    exit.stands("step 1, the exit's detach has returned");

    let first_us = returned_us + settle_us;
    let more_us = first_us + tick_us + settle_us;
    let second_us = more_us + tick_us + settle_us;

    exit.omitted_through(first_us);
    exit.stands("step 2, one settled omission behind the return");

    exit.omitted_through(more_us - 2 * tick_us);
    exit.sight();
    let (survey, _) = exit.round();
    assert!(exit.sighted(&survey), "the survey sights the instance");
    assert_eq!(exit.requests(), 2, "the sighting takes no detach request");
    exit.stands("step 3, a sighting of the instance, which sets the count back");

    assert_eq!(exit.cell.now_us, more_us);
    exit.omitted_through(more_us);
    exit.stands("step 4, one omission more behind the sighting");

    exit.omitted_through(second_us - tick_us);
    exit.held = None;
    for _ in 0..LEAVES {
        if slot(&exit.cell, 1).is_some() {
            exit.omitted_through(exit.cell.now_us);
        }
    }
    assert_eq!(
        slot(&exit.cell, 1),
        None,
        "step 5, the second settled omission in a row: the slot stands {LEAVES} rounds behind it"
    );
    assert!(gone(&exit.cell, 1, exit.candidate));
    assert_eq!(exit.requests(), 2);
    exit.cell.clean();
}

/// The census slot of an exit leaves only behind two settled omissions of the instance behind the return of the
/// exit's detach, and a sighting of the instance sets the count back, as RELEASE-SETTLED and SIGHTING-RESETS have
/// it for the gone mark. The slot is what proves the detach of an instance that lists again behind the gone entry
/// (`Reconciler::relisted`), and one listing that omits an attached instance, as an eventually consistent listing
/// can, is no evidence that the instance is detached. Each round actuates its survey's plan whole.
#[test]
fn the_census_slot_of_an_exit_leaves_only_behind_two_settled_omissions_in_a_row_behind_its_detach_s_return()
 {
    history(Release::Planned);
}

/// The same history with one thing changed: each round ahead of the second settled omission in a row takes the
/// release of the shard's census entry out of the plan it actuates. Every premise and every step of the history
/// then holds, so the scene, the detach request, the omissions, the sighting and the times are sound, and the
/// release is the one step that decides the case above.
#[test]
fn the_history_of_the_settled_slot_holds_where_each_release_waits_for_the_second_settled_omission_in_a_row()
 {
    history(Release::Held);
}
