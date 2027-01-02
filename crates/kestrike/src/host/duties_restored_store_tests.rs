//! Starts behind a store that went back: the shard record and the coverage pages of a backup over the media of later
//! tenures. Each case stands on a volume whose first tenure opened cold, so both root slots hold its session, runs on
//! the kinds of [`KINDS`], and gives its tenures the four maintenance buffers under which one owes a root.
//! The sweep around the root here is the one whose power cuts meet a warm tenure's root, at each round: the tenures of
//! the broad sweeps run over one buffer and write none.

use super::*;
use crate::bind::DeviceKind;
use crate::storage::volume_fixture::OfKind;
use crate::storage::warm_read::floor_tests::{blocks_from, root_sessions};

/// A shared volume over 4096-byte atomic blocks, a local drive's sealed area and an attached volume over 16 KiB atomic
/// blocks.
const KINDS: [Base; 3] = [
    Base::Dropped,
    Base::Single(INSTANCE),
    Base::Single(ATTACHED),
];

/// The outcome and the exit of a start that the root pair holds.
const HELD: (&str, &str) = (
    "Some(RecordBehind)",
    "Refused(Device { outcome: RecordBehind,",
);

struct Volume {
    store: Shared,
    media: Media,
    held: Held,
    acquire: Start,
}

impl Volume {
    fn session(&self) -> u64 {
        session_of(&stored_record(&self.store))
    }

    fn copied(&self) -> (Shared, Media) {
        (copied_store(&self.store), copied_media(&self.media))
    }

    /// The tenure behind this volume's record, cut at `cut` where it is given.
    fn next(
        &self,
        seed: u64,
        fills: &mut u64,
        shape: Shape,
        cut: Option<(u64, u64)>,
    ) -> Result<Left, String> {
        let choices = &mut Choices::of(seed);
        let volume = self.copied();
        tenure(
            volume,
            &self.held,
            choices,
            fills,
            shape,
            &self.acquire,
            cut,
        )
    }
}

/// The session of the last tenure that `record` counts.
fn session_of(record: &ShardRecord) -> u64 {
    (record.generation.get() << 32) + 2 * u64::from(record.attempts)
}

/// Runs `body` over the volume that a first, cold tenure of `over` left at its clean stop.
fn on_each_kind(body: impl Fn(Base, Volume, &mut u64) + Sync) {
    crate::storage::warm_sim::on_case_threads(KINDS.len(), |at| {
        crate::host::serve::tests::inline(|| {
            let over = KINDS[at];
            let _facts = over.facts();
            let _run = crate::storage::device::sim::Run::hold(1);
            crate::storage::volume_fixture::MAINTENANCE_COUNT.set(4);
            let (mut choices, mut fills) = (Choices::of(1), 0);
            let ((store, media), held, acquire) = match over {
                Base::Dropped => {
                    let base = dropped_volume().expect("the dropped volume");
                    let start = Start::Owner;
                    let (empty, fills) = (Held::new(), &mut fills);
                    let first = tenure(base, &empty, &mut choices, fills, PLAIN, &start, None);
                    let first = first.expect("the cold tenure");
                    let held = state_after(&empty, &first.acked, first.acked.len());
                    ((first.store, first.media), held, start)
                }
                _ => sealed_base(over, 0, PLAIN, &mut choices, &mut fills).expect("the base"),
            };
            let volume = Volume {
                store,
                media,
                held,
                acquire,
            };
            let own = Some(volume.session());
            assert_eq!(root_sessions(&volume.media), [own; 2], "{over:?}: premise");
            body(over, volume, &mut fills);
        });
    });
}

impl Volume {
    /// What a start on this volume's media under `store` ends as, with its media and its record left in place.
    fn start(&self, store: &Shared, media: &Media) -> Reopened {
        reopened(store, media, (false, &self.acquire))
    }

    /// The volume that `left` leaves, holding what a start on a copy of it serves.
    fn behind(&self, left: Left) -> Volume {
        let (store, media) = (copied_store(&left.store), copied_media(&left.media));
        let served = match self.start(&store, &media).opened {
            Opened::Live { served, .. } => served,
            other => panic!("the start behind the cut tenure ended {other:?}"),
        };
        let bytes = |(n, got)| match got {
            Got::Bytes(bytes) => Some((n, bytes)),
            Got::Missing | Got::Other(_) => None,
        };
        Volume {
            store: left.store,
            media: left.media,
            held: served.into_iter().filter_map(bytes).collect(),
            acquire: self.acquire.clone(),
        }
    }

    /// The first cut of a next tenure that finds its root and a suffix block of its session on the media, as the volume
    /// a start then opens.
    fn journaled(&self, seed: u64, fills: &mut u64) -> Volume {
        for round in 0..200 {
            let left = self.next(seed, fills, PLAIN, Some((round, 0)));
            let left = left.unwrap_or_else(|failure| panic!("round {round}: {failure}"));
            assert!(left.cut, "premise: the tenure runs to round {round}");
            let own = session_of(&left.record);
            let rooted = root_sessions(&left.media).contains(&Some(own));
            if !rooted || blocks_from(&left.media, &layout(), own) == 0 {
                continue;
            }
            return self.behind(left);
        }
        panic!("no cut finds the tenure's root and a block of it");
    }
}

/// `count` starts in a row on `media` under `store`, each of which the root pair holds: it parks, the fallback drops
/// nothing, the media stay as they are and the record keeps its checkpoint while each start raises its attempt.
fn holds_each(volume: &Volume, store: &Shared, media: &Media, count: u32, case: &str) {
    let (record, before) = (stored_record(store), media.borrow().clone());
    for start in 1..=count {
        let again = volume.start(store, media);
        let Opened::Short { exit, outcome } = &again.opened else {
            panic!("{case}: start {start} ended {:?}", again.opened);
        };
        assert_eq!(outcome, HELD.0, "{case}: start {start}");
        assert!(exit.starts_with(HELD.1), "{case}: start {start}: {exit}");
        assert!(!again.dropped, "{case}: start {start}: {}", again.text);
        assert!(*media.borrow() == before, "{case}: start {start} wrote");
        let raised = ShardRecord {
            attempts: record.attempts + start,
            ..record
        };
        let own = |record: ShardRecord| (record.checkpoint, { record.cut }, record.ancestry);
        let read = stored_record(store);
        assert_eq!(own(read), own(raised), "{case}: start {start}");
        assert_eq!({ read.attempts }, { raised.attempts }, "{case}: {start}");
    }
}

/// The store goes back over three tenures that each left suffix blocks. The first start behind it holds, and so do the
/// four behind that one, of which the last two carry sessions above every root; a standby that takes the shard over
/// holds as well. Before the store went back the same media open.
#[test]
fn each_start_over_a_root_above_its_record_holds_whatever_its_session_and_whichever_host_makes_it()
{
    on_each_kind(|over, volume, fills| {
        let backup = copied_store(&volume.store);
        let mut last = volume.journaled(11, fills);
        for seed in [12, 13] {
            last = last.journaled(seed, fills);
        }
        let case = format!("{over:?}");
        assert_eq!(last.session(), volume.session() + 6, "{case}: premise");
        assert_eq!(
            root_sessions(&last.media).into_iter().max(),
            Some(Some(last.session())),
            "{case}: premise"
        );
        holds_each(&volume, &backup, &last.media, 5, &case);
        assert!(session_of(&stored_record(&backup)) > last.session());
        if matches!(volume.acquire, Start::Owner) {
            let end = match taken_over(&copied_store(&backup), &last.media) {
                Opened::Panicked(end) => end,
                other => panic!("{case}: the standby's start ended {other:?}"),
            };
            assert!(end.contains("RecordBehind"), "{case}: {end}");
        }
    });
}

/// The cuts of one sweep, counted by what they found on the media and in the record of the cut tenure.
#[derive(Debug, Default)]
struct Found {
    /// The record names the tenure's suffix and its root is not on the media.
    named: usize,
    /// The tenure's root waited at the device and did not land whole.
    lost: usize,
    /// The slot of the tenure's root holds no whole root.
    torn: usize,
    /// The root is on the media and no suffix block is.
    rooted: usize,
    /// The root is on the media and the record names no checkpoint of the tenure.
    unpublished: usize,
    /// A suffix block of the tenure is on the media.
    journaled: usize,
}

/// A power cut at each round of a warm tenure of `volume` up to its first suffix blocks, eight draws a round. The
/// tenure writes its root over slot `slot`, and the root in the other slot stays whole at each cut.
fn cut_around_the_root(over: Base, volume: &Volume, slot: usize, fills: u64) -> Found {
    let stood = root_sessions(&volume.media);
    let mut found = Found::default();
    for (round, draw) in (0..200).flat_map(|round| (0..8).map(move |draw| (round, draw))) {
        if draw == 0 && found.journaled > 8 {
            break;
        }
        let case = format!("{over:?} slot {slot} round {round} draw {draw}");
        let left = volume.next(21, &mut { fills }, PLAIN, Some((round, draw)));
        let left = left.unwrap_or_else(|failure| panic!("{case}: {failure}"));
        assert!(left.cut, "{case}: premise: the tenure runs to its cut");
        let own = session_of(&left.record);
        let roots = root_sessions(&left.media);
        assert_eq!(roots[1 - slot], stood[1 - slot], "{case}: the other root");
        let whole = [stood[slot], Some(own), None].contains(&roots[slot]);
        assert!(whole, "{case}: {roots:?}");
        let rooted = roots[slot] == Some(own);
        let journaled = blocks_from(&left.media, &layout(), own) > 0;
        assert!(rooted || !journaled, "{case}: a block without its root");
        let last = left.record.ancestry.as_slice().last();
        let named = last.is_some_and(|suffix| suffix.session == own);
        assert!(named || !rooted, "{case}: a root ahead of its record");
        let published = (left.record.checkpoint).is_some_and(|named| named.session == own);
        let waits = left.waiting.iter().any(|&(unit, _)| unit < 8);
        found.named += usize::from(named && !rooted);
        found.lost += usize::from(waits && !rooted);
        found.torn += usize::from(roots[slot].is_none());
        found.rooted += usize::from(rooted && !journaled);
        found.unpublished += usize::from(rooted && !published);
        found.journaled += usize::from(journaled);

        let media = copied_media(&left.media);
        let again = volume.start(&left.store, &left.media);
        assert!(!again.refused, "{case}:{}", again.text);
        let Opened::Live { warm, served, .. } = again.opened else {
            panic!("{case}: the start ended {:?}", again.opened);
        };
        let (_, marks) = prefix_and_marks(&left.ledger(), &volume.held, &served);
        assert_eq!((warm, marks), (true, Vec::new()), "{case}");

        let backup = copied_store(&volume.store);
        match rooted {
            true => holds_each(volume, &backup, &media, 1, &case),
            false => {
                let opened = volume.start(&backup, &media).opened;
                assert!(matches!(opened, Opened::Live { .. }), "{case}: {opened:?}");
            }
        }
    }
    found
}

/// Power cuts around the root of a warm tenure behind a cold one, whose two roots are one, and of the tenure behind
/// that one, whose slot A holds the later root. A start on what each cut left opens on a prefix of the ledger: between
/// the record write that names the suffix and the root, inside the root's write, and between the root and the tenure's
/// first Publish. No cut takes the root that the tenure found in the other slot, also where it tears the write, which
/// a sealed area's sectors allow. No cut finds a suffix block without the tenure's root, and a start under the store
/// as it stood ahead of the tenure holds exactly where that root is on the media.
#[test]
fn a_power_cut_around_the_tenure_s_root_leaves_a_volume_that_opens_and_no_block_without_its_root() {
    on_each_kind(|over, volume, fills| {
        let whole = volume.next(20, fills, PLAIN, None).expect("the tenure");
        let behind = volume.behind(whole);
        let roots = [Some(behind.session()), Some(volume.session())];
        assert_eq!(root_sessions(&behind.media), roots, "{over:?}");
        let sealed = matches!(over, Base::Single((_, BlockWrite::Sealed)));
        for (volume, slot) in [(&volume, 0), (&behind, 1)] {
            let found = cut_around_the_root(over, volume, slot, *fills);
            let every = [found.named, found.lost, found.rooted, found.journaled];
            let seen = every.into_iter().all(|count| count > 0);
            assert!(seen, "{over:?} slot {slot}: {found:?}");
            assert_eq!(found.torn > 0, sealed, "{over:?} slot {slot}: {found:?}");
            // The second tenure's record reserves the region whole, so its log opens behind a Publish.
            let ahead = found.unpublished > 0;
            assert_eq!(ahead, slot == 0, "{over:?} slot {slot}: {found:?}");
        }
    });
}

/// The root block of an ended tenure lands over its successor's root, since both wrote the slot without the root that
/// each of them read. The store then goes back ahead of the ended tenure: each of five starts still holds. Under the
/// store as the successor left it a start opens. A record from between the two tenures is held while the successor's
/// root stands, and passes once the ended tenure's lies over it: that start opens under the successor's own session.
/// The comparison leaves that open.
#[test]
fn a_root_that_lands_behind_its_successor_s_still_holds_a_start_behind_a_store_that_went_back() {
    on_each_kind(|over, volume, fills| {
        let unit = match over {
            Base::Single((_, BlockWrite::Atomic)) => ATOMIC_UNIT as usize,
            _ => IO_UNIT,
        };
        let cut = |round, draw| {
            let left = volume.next(31, &mut { *fills }, PLAIN, Some((round, draw)));
            left.unwrap_or_else(|failure| panic!("{over:?} round {round}: {failure}"))
        };
        let landed = |left: &Left| {
            let own = Some(session_of(&left.record));
            root_sessions(&left.media)
                .iter()
                .position(|root| *root == own)
        };
        let mut cuts = (0..200).flat_map(|round| (0..8).map(move |draw| cut(round, draw)));
        let waits = |left: &Left| left.waiting.iter().any(|&(unit, _)| unit < 8);
        let lost = cuts.find(|left| waits(left) && landed(left).is_none());
        let lost = lost.expect("a cut that loses the waiting root");
        let late = cuts.find(|left| landed(left).is_some());
        let late = late.expect("a cut that finds the same root on the media");
        let slot = landed(&late).expect("the root landed in this draw");
        let ended = session_of(&late.record);
        let predecessor = volume.behind(lost);
        let between = || copied_store(&predecessor.store);
        let successor = predecessor.journaled(32, fills);
        let case = format!("{over:?}");
        let own = successor.session();
        assert_eq!(root_sessions(&successor.media)[slot], Some(own), "{case}");
        let at = slot * unit..(slot + 1) * unit;
        holds_each(&predecessor, &between(), &successor.media, 1, &case);
        let block = late.media.borrow()[at.clone()].to_vec();
        successor.media.borrow_mut()[at].copy_from_slice(&block);
        let highest = root_sessions(&successor.media).into_iter().max();
        assert_eq!(highest, Some(Some(ended)), "{case}: the floor went down");

        let (store, media) = successor.copied();
        let opened = successor.start(&store, &media).opened;
        assert!(matches!(opened, Opened::Live { .. }), "{case}: {opened:?}");
        let backup = copied_store(&volume.store);
        holds_each(&volume, &backup, &successor.media, 5, &case);

        let (store, media) = (between(), copied_media(&successor.media));
        let opened = predecessor.start(&store, &media).opened;
        assert!(matches!(opened, Opened::Live { .. }), "{case}: {opened:?}");
        assert_eq!(session_of(&stored_record(&store)), own, "{case}: reissued");
    });
}

/// Starts in a store that only goes forward, on a volume whose highest root is a warm tenure's, attach as they do on
/// one that holds RESET roots alone: a restart behind a crash and the three behind it, each under a raised attempt; a
/// standby's takeover, with the displaced owner's restart that ends deposed; the owner beside a standby that lost the
/// race, which ends deposed with no write; the target of a handoff; and a start that finds its checkpoint damaged,
/// whose fallback opens cold.
#[test]
fn a_warm_tenure_s_root_holds_no_start_of_a_store_that_only_goes_forward() {
    on_each_kind(|over, volume, fills| {
        let volume = volume.journaled(41, fills).journaled(42, fills);
        let shown = |opened: &Opened, warm: bool| match opened {
            Opened::Live {
                served,
                warm: opened,
                ..
            } if *opened == warm => served
                .iter()
                .filter_map(|(n, got)| match got {
                    Got::Bytes(bytes) => Some((*n, bytes.clone())),
                    Got::Missing | Got::Other(_) => None,
                })
                .collect::<Held>(),
            other => panic!("{over:?}: the start ended {other:?}"),
        };
        let (store, media) = volume.copied();
        for start in 1..=4 {
            let opened = volume.start(&store, &media).opened;
            assert_eq!(shown(&opened, true), volume.held, "{over:?}: start {start}");
        }
        if matches!(volume.acquire, Start::Owner) {
            let (store, media) = volume.copied();
            let (opened, marks) = returned(&store, &media);
            assert_eq!(marks, Vec::<String>::new());
            assert_eq!(shown(&opened, true), volume.held, "the standby");
            let (store, media) = volume.copied();
            let (stood, before) = (stored_record(&store), media.borrow().clone());
            let lost = unnamed_standby(&store, &media);
            assert!(lost.ends_with("the sequence ended Deposed"), "{lost}");
            assert_eq!(stored_record(&store), stood, "the losing standby");
            assert!(*media.borrow() == before, "the losing standby wrote");
            let opened = volume.start(&store, &media).opened;
            assert_eq!(shown(&opened, true), volume.held, "the owner beside it");
            handed_over(&volume);

            let (store, media) = volume.copied();
            let named = stored_record(&store).checkpoint.expect("a checkpoint");
            let units = (0..named.units).map(|unit| layout().prefix_unit(named.slot, unit));
            for unit in units.map(|unit| unit.expect("a unit of the slot") as usize) {
                media.borrow_mut()[unit * IO_UNIT..(unit + 1) * IO_UNIT].fill(0);
            }
            let again = volume.start(&store, &media);
            assert!(again.dropped, "{over:?}: {}", again.text);
            assert_eq!(shown(&again.opened, false), Held::new(), "{over:?}: cold");
            let own = Some(session_of(&stored_record(&store)));
            assert_eq!(root_sessions(&media), [own; 2], "{over:?}: cold");
        }
    });
}

/// How the standby's start ends under a record that names the owner, as one that lost the race for the shard finds it.
fn unnamed_standby(store: &Shared, media: &Media) -> String {
    use crate::host::recover_tests::{Identity, own_holds};
    let volume = (store.clone(), media.clone());
    let start = || staged_restart_as(Identity::standby(), (volume, own_holds()), read_keys);
    match crate::sim::unwind::caught(start) {
        Err(end) => end,
        Ok(other) => panic!("the losing standby's start ended {other:?}"),
    }
}

/// A planned handoff of `volume` to its standby: the owner's tenure transfers, and the standby's own serves every
/// object the owner held.
fn handed_over(volume: &Volume) {
    use crate::host::duties::roll_tests::Trigger;
    use crate::host::recover_tests::{Identity, own_holds};
    let (registry, mut held) = (own_holds(), volume.held.clone());
    let (mut choices, mut reached) = (Choices::of(43), Reached::default());
    let hosts = [
        (Identity::owner(), Some(Trigger::Transfer)),
        (Identity::standby(), None),
    ];
    let mut carried = volume.copied();
    for (identity, trigger) in hosts {
        let tenure = (&mut held, &mut choices, &mut reached);
        let cycled = run_cycle_as((identity, registry.clone()), carried, tenure, trigger);
        carried = cycled.expect("each host's tenure serves what was held").0;
    }
    let own = session_of(&stored_record(&carried.0));
    assert!(
        root_sessions(&carried.1).contains(&Some(own)),
        "the target's root"
    );
}

/// The write commands a warm tenure puts on the root area of a volume, a local drive and a rotating disk, counted at
/// the device: none up to `Live`, one behind it, and that one ends ahead of the submit of the tenure's first suffix
/// block. It writes one block of the area's unit.
#[test]
fn a_warm_tenure_writes_one_root_behind_live_and_ahead_of_its_first_suffix_block() {
    on_each_kind(|over, volume, fills| {
        let (unit, kinds) = match over {
            Base::Single((_, BlockWrite::Sealed)) => {
                (IO_UNIT as u32, vec![DeviceKind::Nvme, DeviceKind::Hdd])
            }
            Base::Single(_) => (ATOMIC_UNIT, vec![DeviceKind::Ebs]),
            _ => (IO_UNIT as u32, vec![DeviceKind::Ebs]),
        };
        for kind in kinds {
            let _kind = OfKind::hold(match kind {
                DeviceKind::Ebs => |facts| facts.kind = DeviceKind::Ebs,
                DeviceKind::Nvme => |facts| facts.kind = DeviceKind::Nvme,
                DeviceKind::Hdd => |facts| facts.kind = DeviceKind::Hdd,
            });
            one_root_ahead_of_the_first_block(&volume, fills, unit, &format!("{over:?} {kind:?}"));
        }
    });
}

/// The next tenure of `volume` writes one root of `unit` bytes, behind `Live` and ended ahead of its first block.
fn one_root_ahead_of_the_first_block(volume: &Volume, fills: &mut u64, unit: u32, case: &str) {
    use crate::host::serve::loop_tests::ROUND_START;
    let device = Rc::new(RefCell::new(None));
    let rounds = Rc::new(RefCell::new(Vec::new()));
    let (seen, counted) = (Rc::clone(&device), Rc::clone(&rounds));
    let _unobserved = Unobserved;
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |turn, control| {
            counted
                .borrow_mut()
                .push((turn, control.accepted(Operation::Write)));
            seen.replace(Some(control.clone()));
        })));
    });
    let left = volume.next(51, fills, PLAIN, None).expect("the tenure");
    let ahead = (rounds.borrow().iter())
        .rfind(|(turn, _)| *turn <= left.first)
        .copied();
    assert_eq!(
        ahead.map(|(_, writes)| writes),
        Some(0),
        "{case}: up to Live"
    );
    let control = device.borrow().clone().expect("a round started");
    let capture = control.capture();
    assert!(!capture.overflow, "{case}: premise");
    let blocks = (layout().units - crate::storage::warm_sim::region()) * IO_UNIT as u64
        ..layout().units * IO_UNIT as u64;
    let write = |event: &Captured| match event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } => Some((*token, *device)),
        _ => None,
    };
    let writes =
        || (capture.events.iter().enumerate()).filter_map(|(at, event)| Some((at, write(event)?)));
    let roots: Vec<_> = writes()
        .filter(|(_, (_, range))| range.start() < 8 * IO_UNIT as u64)
        .collect();
    let [(_, (root, range))] = roots[..] else {
        panic!("{case}: the tenure wrote {} roots", roots.len());
    };
    assert_eq!(range.byte_len(), unit, "{case}");
    let ended = (capture.events.iter())
        .position(|event| matches!(event, Captured::Delivered { token, .. } if *token == root));
    let first = writes().find(|(_, (_, range))| blocks.contains(&range.start()));
    let first = first.map(|(at, _)| at);
    assert!(
        ended.is_some() && ended < first,
        "{case}: {ended:?} {first:?}"
    );
    let own = Some(session_of(&left.record));
    assert!(root_sessions(&left.media).contains(&own), "{case}");
}

/// A device whose root slot takes no write, over two starts in a row. Each tenure tries its root three times, counts
/// the three as write errors, journals its changes with no root of its own and ends by its stop, and the next start
/// serves what it left.
#[test]
fn a_root_unit_that_refuses_each_write_ends_no_tenure_and_leaves_its_journal_as_today() {
    use crate::host::serve::loop_tests::ROUND_START;
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::Fault;
    on_each_kind(|over, volume, fills| {
        let roots = root_sessions(&volume.media);
        let mut volume = volume;
        for start in [1, 2] {
            let case = format!("{over:?} start {start}");
            let refused = Rc::new(Cell::new(0));
            let counted = Rc::clone(&refused);
            let _unobserved = Unobserved;
            ROUND_START.with(|observer| {
                observer.replace(Some(Box::new(move |_, control| {
                    let capture = control.capture();
                    let roots = capture.events.iter().filter_map(|event| match event {
                        Captured::Submitted {
                            token,
                            operation: Operation::Write,
                            device,
                            ..
                        } if device.start() < 8 * IO_UNIT as u64 => Some(*token),
                        _ => None,
                    });
                    for token in roots.skip(counted.get()) {
                        control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                        counted.set(counted.get() + 1);
                    }
                })));
            });
            let left = volume.next(61 + start, fills, PLAIN, None);
            let left = left.unwrap_or_else(|failure| panic!("{case}: {failure}"));
            assert_eq!(left.ended, Some(Exit::Stopped), "{case}");
            assert_eq!(refused.get(), 3, "{case}: the tries of the root");
            assert_eq!(root_sessions(&left.media), roots, "{case}");
            let own = session_of(&left.record);
            assert!(blocks_from(&left.media, &layout(), own) > 0, "{case}");
            let held = state_after(&volume.held, &left.acked, left.acked.len());
            volume = volume.behind(left);
            assert_eq!(volume.held, held, "{case}: what the next start serves");
        }
    });
}
