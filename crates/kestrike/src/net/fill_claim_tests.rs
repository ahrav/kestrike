use crate::storage::owner_fixture::{
    Device, Shape, SimControl, TestPlatform, invalidate, reserve, storage_joining_filling,
};
use crate::storage::volume_fixture::{BUFFER, arena_with};
use crate::storage::{IO_UNIT, ReceiveError, Storage, WorkBudget, WritableFill};

use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, network};
use super::owner::OwnerConfig;
use super::owner_tests::{Mux, OWNER, PRINCIPALS, TestOwner, key, payload, pool, start_on};
use super::put::PutConfig;
use super::put_tests::{error, ready_upload_from, request, scene_over};

const UNIT: u32 = IO_UNIT as u32;

const JOIN: u32 = 2 * UNIT;

const _: () = assert!(BUFFER == 2 * JOIN);

const FILLS: usize = 32;

const SHAPE: Shape = Shape {
    units: 256,
    slots: 40,
};

const INTERVALS: u64 = 8;

const UPLOAD: u8 = 7;

const PEER: usize = 1;

struct Local<'s, 'a> {
    fill: WritableFill<'s, 'a, TestPlatform>,
    name: u8,
    body: Vec<u8>,
    taken: usize,
}

struct Fills<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    written: Vec<Local<'s, 'a>>,
    refused: Option<Local<'s, 'a>>,
    names: u8,
}

impl<'s, 'a> Fills<'s, 'a> {
    fn over(storage: &'s Storage<TestPlatform>) -> Self {
        Self {
            storage,
            written: Vec::new(),
            refused: None,
            names: 16,
        }
    }

    fn reserve(&mut self, owner: &TestOwner<'s, 'a, '_>, len: usize, units: u32) -> Local<'s, 'a> {
        self.names += 1;
        let fill = reserve(self.storage, &key(self.names), 0, len).expect("a fill");
        assert_eq!(
            owner.fill_progress(&fill).len_units,
            units,
            "premise: a body of {len} bytes is a record of {units} units"
        );
        Local {
            fill,
            name: self.names,
            body: payload(len, u64::from(self.names)),
            taken: 0,
        }
    }

    fn shorts(&mut self, owner: &mut TestOwner<'s, 'a, '_>, count: u64) -> u64 {
        for opened in 0..count {
            let mut local = match self.refused.take() {
                Some(local) => local,
                None => self.reserve(owner, 5_000, 2),
            };
            if !offer(owner, &mut local) {
                self.refused = Some(local);
                return opened;
            }
            self.written.push(local);
        }
        count
    }

    fn end(self) {
        for local in self.written.into_iter().chain(self.refused) {
            local.fill.abort();
        }
    }
}

fn offer<'s, 'a>(owner: &mut TestOwner<'s, 'a, '_>, local: &mut Local<'s, 'a>) -> bool {
    let mut budget = WorkBudget::with_io(0, 4, usize::MAX);
    let rest = &local.body[local.taken..];
    if let Ok(count) = owner.receive_fill(&mut local.fill, rest, &mut budget) {
        local.taken += count;
    }
    let progress = owner.fill_progress(&local.fill);
    progress.submitted_units == progress.len_units
}

struct Case<'s, 'a, 'm> {
    owner: TestOwner<'s, 'a, 'm>,
    control: SimControl,
    fills: Fills<'s, 'a>,
    polls: u64,
    commands: u64,
}

fn allowing(commands: usize) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            commands,
            ..OWNER.put
        },
        ..OWNER
    }
}

fn case(config: OwnerConfig, body: impl FnOnce(Case<'_, '_, '_>)) {
    let commands = config.put.commands as u64;
    let storage = storage_joining_filling(JOIN, SHAPE, FILLS);
    let buffers = arena_with(8, FILLS as u32 + 1);
    let receive = pool();
    let (_client_end, owner_end, _net) = network(64, 8384, 33, [Faults::default(); 2]);
    let device = Device::new(&storage, &buffers);
    let (owner, control) = start_on(
        config,
        &storage,
        device,
        &receive,
        Mux::new(vec![owner_end]),
    );
    body(Case {
        owner,
        control,
        fills: Fills::over(&storage),
        polls: 0,
        commands,
    });
}

impl Case<'_, '_, '_> {
    fn poll(&mut self) {
        self.control.tick(64);
        let before = self.owner.volume_report().writes_submitted;
        self.owner.poll(self.polls * 100);
        let submitted = self.owner.volume_report().writes_submitted - before;
        assert!(
            submitted <= self.commands,
            "poll {}: {submitted} write commands above the turn's allowance of {}",
            self.polls,
            self.commands
        );
        self.polls += 1;
    }

    fn shorts(&mut self, count: u64) -> u64 {
        self.fills.shorts(&mut self.owner, count)
    }
}

fn longer_segment(commands: u64, each: u64, runs: u64, polls_short: u64) {
    let context = format!("{commands} write commands a turn, {each} short fills an interval");
    case(allowing(commands as usize), |mut case| {
        let before = case.owner.volume_report().writes_submitted;
        case.poll();
        let mut opened = case.shorts(each);
        case.poll();
        assert!(
            opened >= commands && case.owner.volume_report().writes_submitted - before == commands,
            "{context}, premise: the poll spent its whole allowance on the {opened} runs the short fills opened"
        );
        let mut longer = case.fills.reserve(&case.owner, 15_000, BUFFER / UNIT);
        let mut refusal = None;
        let mut submit = None;
        let mut later = Vec::new();
        for _ in 0..INTERVALS {
            let shorts = case.shorts(each);
            opened += shorts;
            if submit.is_some() {
                later.push(shorts);
            } else if offer(&mut case.owner, &mut longer) {
                submit = Some(case.polls);
            } else if refusal.is_none() {
                let waiting = opened - (case.owner.volume_report().writes_submitted - before);
                assert!(
                    shorts >= commands && waiting == runs,
                    "{context}, premise: the segment is refused behind {runs} waiting runs: {waiting}, {shorts} of them opened in this interval"
                );
                refusal = Some((case.polls, waiting));
            }
            case.poll();
        }
        let (refused, waiting) = refusal.expect("premise: the segment's first offer is refused");
        let bound = waiting.div_ceil(commands) - polls_short;
        assert_eq!(
            submit.map(|polls| polls - refused <= bound),
            Some(true),
            "{context}: refused behind {waiting} waiting runs, the segment is submitted within {bound} polls; its submit came {:?} polls behind the refusal, in {INTERVALS} intervals",
            submit.map(|polls| polls - refused)
        );
        assert!(
            later.len() >= 2 && later.iter().all(|&shorts| shorts >= 1),
            "{context}: behind the segment's submit the short fills open a run in every interval: {later:?}"
        );
        longer.fill.abort();
        case.fills.end();
    });
}

/// The segment's submit comes within `ceil(waiting / commands)` polls of its first refusal, where `waiting` counts the runs that wait at that refusal.
#[test]
fn a_longer_segment_refused_behind_open_runs_is_submitted_within_the_polls_its_waiting_runs_take() {
    for (commands, each, runs) in [(1, 1, 1), (1, 2, 3), (2, 2, 2), (2, 3, 4)] {
        longer_segment(commands, each, runs, 0);
    }
}

#[test]
#[should_panic(
    expected = "1 write commands a turn, 2 short fills an interval: refused behind 3 waiting runs, the segment is submitted within 2 polls; its submit came Some(3) polls behind the refusal"
)]
fn negative_control_a_bound_one_poll_short_fails_for_three_waiting_runs() {
    longer_segment(1, 2, 3, 1);
}

#[derive(Debug, Clone, Copy)]
enum End {
    Abort,
    Revocation,
}

/// At one write command a turn the segment takes the claim behind one waiting run. The claim refuses the next short fill until the segment's fill ends, and that short fill opens its run at its next offer.
#[test]
fn a_claim_ends_when_its_fill_is_aborted_or_revoked() {
    for end in [End::Abort, End::Revocation] {
        case(allowing(1), |mut case| {
            case.poll();
            assert_eq!(case.shorts(1), 1);
            case.poll();
            assert_eq!(case.shorts(1), 1);
            let mut longer = case.fills.reserve(&case.owner, 15_000, BUFFER / UNIT);
            assert!(
                !offer(&mut case.owner, &mut longer) && case.shorts(1) == 0,
                "{end:?}, premise: the segment is refused behind the waiting run and its claim refuses the next short fill"
            );
            let revoked = match end {
                End::Abort => {
                    longer.fill.abort();
                    None
                }
                End::Revocation => {
                    invalidate(case.fills.storage, &key(longer.name)).expect("an invalidation");
                    let mut none = WorkBudget::with_io(0, 0, usize::MAX);
                    assert_eq!(
                        case.owner.receive_fill(&mut longer.fill, &[], &mut none),
                        Err(ReceiveError::Revoked),
                        "premise: the invalidation revoked the segment's fill"
                    );
                    Some(longer)
                }
            };
            assert_eq!(
                case.shorts(1),
                1,
                "{end:?}: behind the abort of the claim's fill, or behind its revocation while the fill is live, the short fill opens its run"
            );
            if let Some(longer) = revoked {
                longer.fill.abort();
            }
            case.fills.end();
        });
    }
}

#[test]
fn an_upload_takes_its_command_ahead_of_a_longer_segment_that_holds_the_claim() {
    for len in [1000, FRAGMENT_LEN as usize] {
        let storage = storage_joining_filling(JOIN, SHAPE, FILLS);
        scene_over(storage, allowing(1), &PRINCIPALS, |mut scene| {
            let at = request(1, 1);
            let object = payload(len, 41);
            assert!(
                len == 1000 || len >= JOIN as usize,
                "premise: the second upload's payload alone fills the join, so its record is longer and its segment is its own command"
            );
            let serial = ready_upload_from(&mut scene, PEER, at, UPLOAD, &object);
            let mut fills = Fills::over(scene.storage);
            let before = scene.owner.volume_report().writes_submitted;
            let mut opened = fills.shorts(&mut scene.owner, 2);
            scene.turns(1);
            opened += fills.shorts(&mut scene.owner, 2);
            let mut longer = fills.reserve(&scene.owner, 15_000, BUFFER / UNIT);
            let refused = !offer(&mut scene.owner, &mut longer);
            let waiting = opened - (scene.owner.volume_report().writes_submitted - before);
            assert!(
                refused && waiting == 3,
                "an upload of {len} bytes, premise: the segment is refused behind three waiting runs: {waiting}"
            );
            let commands = scene.owner.put_report().write_commands;
            let (header, fragment) = scene.fragment_from(PEER, at, serial, UPLOAD, &object, 0);
            scene.inject_edited(PEER, &header, &fragment, |_| {});
            let (mut served, mut submitted) = (None, None);
            let mut turns = Vec::new();
            for turn in 1..=6 {
                let device = scene.owner.volume_report().writes_submitted;
                scene.turns(1);
                turns.push(scene.owner.volume_report().writes_submitted - device);
                if served.is_none() && scene.owner.put_report().write_commands > commands {
                    served = Some(turn);
                }
                let shorts = fills.shorts(&mut scene.owner, 1);
                if submitted.is_none() {
                    assert_eq!(
                        shorts, 0,
                        "an upload of {len} bytes, turn {turn}: no short fill opens a run ahead of the claim's segment"
                    );
                    if offer(&mut scene.owner, &mut longer) {
                        submitted = Some(turn);
                    }
                }
            }
            assert_eq!(
                (served, submitted),
                (Some(4), Some(4)),
                "an upload of {len} bytes: its write command is counted in turn 4, behind the three turns that submit the waiting runs one a turn, and the segment is submitted at its first offer behind that turn"
            );
            assert!(
                turns[..4] == [1, 1, 1, 1] && turns.iter().all(|&submitted| submitted <= 1),
                "an upload of {len} bytes: each of the first four turns submits one write command, the three waiting runs and then the upload's, and no turn submits more: {turns:?}"
            );
            scene.turns(20);
            let errors: Vec<_> = (scene.replies(PEER).iter())
                .filter(|reply| reply.request == at)
                .filter_map(error)
                .collect();
            assert_eq!(errors, [], "an upload of {len} bytes meets no error");
            assert!(scene.visible(UPLOAD), "the upload's object publishes");
            longer.fill.abort();
            fills.end();
        });
    }
}
