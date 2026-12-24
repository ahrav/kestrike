//! The restart form's tap without hardware: the wrapper over the restart's device trait passes every step to its
//! device unchanged and keeps the self Preempt-and-Abort's times and each Report whole, and the trial takes
//! from those taps its Reports and its fence, confirmed by Report #2 alone.

use std::time::{Duration, Instant};

use super::super::cases::tapped;
use super::super::pace::Wall;
use super::super::reading::{Trial, Word};
use super::super::reserve::Table;
use super::super::session::{limits, pair};
use super::super::tap::{Tapped, Taps};
use super::{PLAN, Rig};
use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
use crate::failover::identity::Exhid;
use crate::failover::restart::{Device, Driver, Failed};
use crate::storage::gate_fixture::{bounds_of, encode_report, foreign};
use crate::storage::{LineagePreempt, ReservationCommand, SelfPreempt};

/// A restart device that notes each step it is given, with the step's argument, and answers a Report with the
/// bytes of its ordinal and the self-preempt with the result a case set. Its self-preempt notes the time of its
/// call and then takes a millisecond, so the times around it differ from the time inside it.
#[derive(Default)]
struct Card {
    steps: Vec<String>,
    reports: u8,
    preempt_ends: Option<Failed>,
    preempted_at: Option<Instant>,
}

impl Device for Card {
    fn start(&mut self) -> Result<(), Driver> {
        self.steps.push("start".to_owned());
        Ok(())
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.steps.push("ready".to_owned());
        Ok(())
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.steps.push(format!("set_host_id {exhid:?}"));
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.reports += 1;
        self.steps.push(format!("report {}", self.reports));
        // The third Report fails: it leaves no bytes.
        match self.reports {
            3 => Err(Failed(None)),
            ordinal => Ok(vec![ordinal; 64]),
        }
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.steps.push(format!("preempt {preempt:?}"));
        self.preempted_at = Some(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
        self.preempt_ends.map_or(Ok(()), Err)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.steps.push(format!("register {own:?}"));
        Ok(())
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.steps.push(format!("preempt_lineage {preempt:?}"));
        Ok(())
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.steps.push(format!("acquire {own:?}"));
        Ok(())
    }
}

/// A Report's bytes that show `own` holding, beside a third registrant that holds nothing where `beside`.
fn held_by(own: Pair, beside: bool) -> Vec<u8> {
    let row = |pair, holder| Registrant {
        cntlid: 1,
        pair,
        holder,
    };
    let third = beside.then(|| row(foreign(), false));
    let rows: Vec<Registrant> = [row(own, true)].into_iter().chain(third).collect();
    encode_report(2, &rows)
}

/// The tap passes every step to its device unchanged, in order and with its argument, and returns what the
/// device returned. It keeps each Report that ended with success, whole and in order, and none of a Report that
/// failed. It keeps the self Preempt-and-Abort's result with a time read ahead of the step and one read behind
/// its return: the device's own reading inside the step lies between the two, and the step's millisecond lies
/// between the device's reading and the second. A self-preempt that failed is returned as it failed.
#[test]
fn the_tap_passes_every_step_on_unchanged_and_keeps_the_preempts_times_and_each_report() {
    let (own, holder, bounds) = (pair(2), pair(1), bounds_of(limits()));
    let entries = [Registrant {
        cntlid: 1,
        pair: own,
        holder: true,
    }];
    let shown = Report {
        submitted_at: 0,
        rtype: ReservationType::ExclusiveAccess,
        regctl: 1,
        entries: &entries,
    };
    let own_preempt = SelfPreempt::from_report(&shown, &bounds, own).expect("the own pair holds");
    let seen = Table::parse(&held_by(holder, false), limits(), own).unwrap();
    let lineage = match seen.preempt_of(holder, own, &bounds) {
        Ok(ReservationCommand::PreemptLineage(lineage)) => lineage,
        other => panic!("the preempt of the holder's key: {other:?}"),
    };
    let mut card = Card::default();
    let mut tapped = Tapped::new(&mut card);
    assert_eq!(tapped.start(), Ok(()));
    assert_eq!(tapped.ready(), Ok(()));
    assert_eq!(tapped.set_host_id(own.exhid), Ok(()));
    assert_eq!(tapped.report(), Ok(vec![1; 64]));
    assert_eq!(tapped.preempt(own_preempt), Ok(()));
    assert_eq!(tapped.register(own), Ok(()));
    assert_eq!(tapped.preempt_lineage(lineage), Ok(()));
    assert_eq!(tapped.report(), Ok(vec![2; 64]));
    assert_eq!(tapped.report(), Err(Failed(None)));
    let taps = tapped.into_taps();
    let steps = [
        "start".to_owned(),
        "ready".to_owned(),
        format!("set_host_id {:?}", own.exhid),
        "report 1".to_owned(),
        format!("preempt {own_preempt:?}"),
        format!("register {own:?}"),
        format!("preempt_lineage {lineage:?}"),
        "report 2".to_owned(),
        "report 3".to_owned(),
    ];
    assert_eq!(card.steps, steps);
    let kept: Vec<&[u8]> = taps.reports.iter().map(|(_, bytes)| &bytes[..]).collect();
    assert_eq!(kept, [&[1; 64][..], &[2; 64][..]]);
    let (start, end, ended) = taps.preempt.expect("the self-preempt's times");
    let inside = card.preempted_at.expect("the device's own reading");
    assert_eq!(ended, Ok(()));
    assert!(
        start <= inside && inside + Duration::from_millis(1) <= end,
        "the times stand around the step"
    );
    assert!(taps.reports[0].0 <= start && end <= taps.reports[1].0);

    let mut failing = Card {
        preempt_ends: Some(Failed(None)),
        ..Card::default()
    };
    let mut tapped = Tapped::new(&mut failing);
    assert_eq!(tapped.preempt(own_preempt), Err(Failed(None)));
    let (.., ended) = tapped.into_taps().preempt.expect("the failed self-preempt");
    assert_eq!(ended, Err(Failed(None)));
}

/// A restart form's trial takes its Reports and its fence from the taps. Report #1 shows the own pair holding
/// beside a third registrant and Report #2 shows it holding alone: the trial keeps both whole under their
/// steps, its fence holds the self-preempt's two times on the side's clock and its success, and the fence is
/// confirmed by Report #2, as the sole registrant. A restart that sent no self-preempt, a self-preempt that
/// failed, and a Report that refuses its parse each fail the trial; the unparsed Report's bytes are kept in a
/// note.
#[test]
fn a_restarts_trial_takes_its_fence_from_the_taps_and_its_confirmation_from_report_two() {
    let (rig, _) = Rig::new();
    let side = rig.side(1, 9, PLAN);
    let own = pair(1);
    let pace = Wall(Instant::now());
    let at = |millis: u64| pace.0 + Duration::from_millis(millis);
    let both = || vec![(at(1), held_by(own, true)), (at(4), held_by(own, false))];
    let read = |taps: &Taps| {
        let mut trial = Trial::new(0, side.inputs.region_of(0));
        tapped(&side, &pace, &mut trial, taps);
        trial
    };
    let taps = Taps {
        preempt: Some((at(2), at(3), Ok(()))),
        reports: both(),
    };
    let trial = read(&taps);
    let steps: Vec<(&str, u64, usize)> = trial
        .reports
        .iter()
        .map(|(step, at, shown)| (*step, *at, shown.registrants.len()))
        .collect();
    assert_eq!(
        steps,
        [("report-1", 1_000_000, 2), ("report-2", 4_000_000, 1)]
    );
    let fence = trial.fence.as_ref().expect("the self-preempt is the fence");
    assert_eq!((fence.start, fence.end), (2_000_000, 3_000_000));
    assert_eq!((&fence.ended, fence.sole_registrant), (&Ok(()), Some(true)));
    assert_eq!(
        (trial.fault.as_deref(), trial.word()),
        (None, Word::Counted)
    );

    let unsent = read(&Taps {
        preempt: None,
        reports: both(),
    });
    let fault = "the restart sent no self Preempt-and-Abort";
    assert_eq!(
        (unsent.fault.as_deref(), unsent.word()),
        (Some(fault), Word::Failure)
    );
    let failed = read(&Taps {
        preempt: Some((at(2), at(3), Err(Failed(None)))),
        reports: both(),
    });
    let ended = failed.fence.as_ref().map(|fence| fence.ended.clone());
    assert_eq!(
        (ended, failed.word()),
        (Some(Err("Failed(None)".to_owned())), Word::Failure)
    );
    let unparsed = read(&Taps {
        preempt: Some((at(2), at(3), Ok(()))),
        reports: vec![(at(1), held_by(own, true)), (at(4), vec![0xab; 8])],
    });
    let fault = unparsed.fault.as_deref().expect("the Report's refusal");
    assert!(
        fault.starts_with("Report #2 refused its parse: "),
        "{fault}"
    );
    let note = &unparsed.notes[0];
    assert!(
        note.1.ends_with("; its bytes: abababababababab"),
        "{note:?}"
    );
    assert_eq!(
        (unparsed.reports.len(), note.0, unparsed.word()),
        (1, 4_000_000, Word::Failure)
    );
}
