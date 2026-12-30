use super::super::super::super::allocation::AllocationId;
use super::super::super::super::claim_exit_tests::judged;
use super::super::super::super::device::BlockWrite;
use super::super::super::super::layout::IO_UNIT;
use super::super::super::super::publication_tests::drain as serve;
use super::super::super::super::seeded::SplitMix64;
use super::super::super::super::volume_fixture::{OfKind, OneBlock};
use super::super::super::super::writable_tests::reserve_at;
use super::super::super::super::{CacheVersion, WritableFill};
use super::super::super::removed_slot_tests::invalidate;
use super::super::super::tail::FAIL_PAGE;
use super::super::sim_tests::{SUFFIX_LIMITS, layout, storage_changed};
use super::*;
use crate::bind::DeviceKind;
use crate::failover::records::Suffix;

const BODY: usize = IO_UNIT;
const PLAIN: std::ops::RangeInclusive<u8> = 1..=8;
const RECORDED: std::ops::RangeInclusive<u8> = 11..=20;
const REMOVED: [u8; 2] = [19, 20];
const REPLACED: std::ops::RangeInclusive<u8> = 11..=14;
const NEW: std::ops::RangeInclusive<u8> = 31..=33;

/// How the first tenure ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Answered,
    Between,
    FailedPage,
    Stop,
}

impl End {
    pub(crate) const ALL: [Self; 4] = [Self::Answered, Self::Between, Self::FailedPage, Self::Stop];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Answered => "behind-the-answer",
            Self::Between => "between-remove-and-insert",
            Self::FailedPage => "behind-a-failed-page",
            Self::Stop => "stop-with-a-page-open",
        }
    }

    pub(crate) fn named(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|end| end.word() == word)
    }
}

/// What the second tenure needs of the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Left {
    pub(crate) captured: Captured,
    pub(crate) suffix: [u64; 4],
}

impl Left {
    pub(crate) fn line(&self) -> String {
        let [session, start, certified, end] = self.suffix;
        format!(
            "{} suffix {session} {start} {certified} {end}",
            self.captured.line()
        )
    }

    pub(crate) fn parse(line: &str) -> Option<Self> {
        let (captured, suffix) = line.split_once(" suffix ")?;
        let suffix: Vec<u64> =
            (suffix.split(' ').map(str::parse).collect::<Result<_, _>>()).ok()?;
        let left = Self {
            captured: Captured::parse(captured)?,
            suffix: suffix.try_into().ok()?,
        };
        (left.line() == line).then_some(left)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Ends {
    pub(crate) ends: u64,
    pub(crate) keys: u64,
    pub(crate) own: u64,
    pub(crate) before: u64,
    pub(crate) missed: u64,
    pub(crate) other_bytes: u64,
    pub(crate) lost: u64,
    pub(crate) removed_came_back: u64,
    pub(crate) held_twice: u64,
}

impl Ends {
    pub(crate) fn add(&mut self, other: Self) {
        self.ends += other.ends;
        self.keys += other.keys;
        self.own += other.own;
        self.before += other.before;
        self.missed += other.missed;
        self.other_bytes += other.other_bytes;
        self.lost += other.lost;
        self.removed_came_back += other.removed_came_back;
        self.held_twice += other.held_twice;
    }

    pub(crate) fn held(&self) -> bool {
        let faults = [
            self.other_bytes,
            self.lost,
            self.removed_came_back,
            self.held_twice,
        ];
        self.ends > 0 && self.keys > 0 && faults == [0; 4]
    }

    pub(crate) fn line(&self) -> String {
        format!(
            "ends={} keys={} own={} before={} missed={} other_bytes={} lost={} removed_came_back={} held_twice={}",
            self.ends,
            self.keys,
            self.own,
            self.before,
            self.missed,
            self.other_bytes,
            self.lost,
            self.removed_came_back,
            self.held_twice
        )
    }

    pub(crate) fn parse(line: &str) -> Option<Self> {
        let mut words = line.split(' ');
        let mut field = |name: &str| {
            words
                .next()?
                .strip_prefix(name)?
                .strip_prefix('=')?
                .parse()
                .ok()
        };
        let ends = Self {
            ends: field("ends")?,
            keys: field("keys")?,
            own: field("own")?,
            before: field("before")?,
            missed: field("missed")?,
            other_bytes: field("other_bytes")?,
            lost: field("lost")?,
            removed_came_back: field("removed_came_back")?,
            held_twice: field("held_twice")?,
        };
        (ends.line() == line).then_some(ends)
    }
}

fn roomy() -> Storage<TestPlatform> {
    storage_changed(|config| {
        config.body_cap = 5 * IO_UNIT;
        config.volume.shared_tails = true;
        config.volume.kept_tails = 64;
        config.volume.write_join = 4 * IO_UNIT as u32;
    })
}

fn body(n: u8, version: u64) -> Vec<u8> {
    let mut words = SplitMix64::new(u64::from(n) << 8 | version);
    let bytes = (0..BODY / 8).flat_map(|_| words.next_u64().to_le_bytes());
    bytes.collect()
}

fn filled<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    (n, version): (u8, u64),
    out: &mut Vec<ReadEvent<'a>>,
) {
    let bytes = body(n, version);
    let fill: Result<WritableFill<'s, 'a, TestPlatform>, _> =
        reserve_at(storage, &key(n), CacheVersion(version), 0, BODY);
    let mut fill = fill.expect("a reservation");
    let mut taken = 0;
    wait(R::PATIENCE, &format!("key {n}'s own unit"), || {
        if let Ok(count) = fill.receive(volume, &bytes[taken..], &mut ample_io()) {
            taken += count;
        }
        volume.flush_writes();
        rig.step(volume, out);
        out.clear();
        let progress = fill.progress(volume);
        assert!(!progress.failed, "key {n}: a write failed");
        (taken == BODY && progress.is_ready()).then_some(())
    });
    drop(
        fill.publish(volume, DEADLINE, TRIES, &mut budget())
            .expect("published"),
    );
    for shard in 0..2 {
        (storage.service_fills(ShardIndex(shard), 8, &mut WorkBudget::new(1 << 20))).unwrap();
    }
}

fn journaled<'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &Storage<TestPlatform>,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
) {
    wait(R::PATIENCE, "the journal", || {
        rig.step(volume, out);
        out.clear();
        let idle = storage.pool().capture_lock().unwrap().suffix.idle();
        (idle && volume.metadata.delta.is_none()).then_some(())
    });
    serve(storage);
}

fn paged_out<'a, R: Rig<'a>>(
    rig: &mut R,
    storage: &Storage<TestPlatform>,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
) {
    volume.page_waits(false);
    wait(R::PATIENCE, "the open page's end", || {
        volume.flush_writes();
        rig.step(volume, out);
        out.clear();
        (!volume.pages_stand()).then_some(())
    });
    volume.page_waits(true);
    journaled(rig, storage, volume, out);
}

pub(crate) fn first<'a, R: Rig<'a>>(
    rig: &mut R,
    authority: ServingAuthority,
    end: End,
    told: impl Fn(&Left),
) -> Left {
    let storage = roomy();
    let (tenure, session) = (authority.session().shard(), authority.session().get());
    let mut volume = rig.attach(&storage, authority.laid_out(layout()));
    let mut out = Vec::with_capacity(16);
    open(rig, &mut volume, &mut out);
    for n in PLAIN {
        drop(publish(rig, &storage, &mut volume, n, &mut out));
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(&storage);
    let mut possible = PossiblyNamed::new((tenure, session), layout(), None);
    let checkpoint = Checkpoint {
        shard: tenure,
        session,
        capture: CAPTURE,
    };
    let write = volume.metadata.area.block_write();
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), write),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    for unit in 0..stage.units().len() as u32 {
        (volume.stage_unit_write(&possible, &mut stage, unit)).unwrap();
        wait(R::PATIENCE, "a checkpoint unit", || {
            rig.step(&mut volume, &mut out);
            out.clear();
            volume.take_unit()
        });
    }
    let captured = Captured {
        named: stage.named(),
        entries: entries.len(),
    };
    volume.certify_to(u64::MAX);
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 16,
    };
    let limits = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), tenure), limits, own, 0));
    assert_eq!(opened, Ok(true), "the suffix log opens");

    for n in RECORDED {
        filled(rig, &storage, &mut volume, (n, 1), &mut out);
    }
    paged_out(rig, &storage, &mut volume, &mut out);
    for n in REMOVED {
        assert!(invalidate(&storage, n), "key {n} was resident");
    }
    journaled(rig, &storage, &mut volume, &mut out);
    let replaced = REPLACED.map(|n| (n, 2));
    for named in NEW.map(|n| (n, 1)).chain(replaced) {
        filled(rig, &storage, &mut volume, named, &mut out);
    }
    assert!(volume.pages_stand(), "the answered fills' page is open");
    match end {
        End::Answered => {}
        End::Between => journaled(rig, &storage, &mut volume, &mut out),
        End::FailedPage => {
            FAIL_PAGE.set(true);
            paged_out(rig, &storage, &mut volume, &mut out);
            FAIL_PAGE.set(false);
        }
        End::Stop => paged_out(rig, &storage, &mut volume, &mut out),
    }
    assert_eq!(
        volume.pages_stand(),
        matches!(end, End::Answered | End::Between)
    );
    let recorded = storage.with_suffix(|log| log.recorded()).unwrap();
    let left = Left {
        captured,
        suffix: [
            recorded.session,
            recorded.start,
            recorded.certified,
            recorded.end,
        ],
    };
    told(&left);
    drop(out);
    match end {
        End::Stop => rig.close(volume),
        _ => rig.fault(volume, captured),
    }
    left
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Version(u64),
    Missed,
    OtherBytes,
}

fn may_read(end: End, n: u8) -> &'static [Found] {
    use Found::{Missed, Version};
    let stopped = end == End::Stop;
    match n {
        _ if REMOVED.contains(&n) => &[Missed],
        _ if REPLACED.contains(&n) => match end {
            End::Answered => &[Version(1), Missed],
            End::Between | End::FailedPage => &[Missed],
            End::Stop => &[Version(2)],
        },
        _ if NEW.contains(&n) && !stopped => &[Missed],
        _ => &[Version(1)],
    }
}

fn judged_key(ends: &mut Ends, end: End, n: u8, found: Found) {
    ends.keys += 1;
    let newest = if REPLACED.contains(&n) { 2 } else { 1 };
    match found {
        Found::Version(version) if version == newest => ends.own += 1,
        Found::Version(_) => ends.before += 1,
        Found::Missed => ends.missed += 1,
        Found::OtherBytes => ends.other_bytes += 1,
    }
    if may_read(end, n).contains(&found) || found == Found::OtherBytes {
        return;
    }
    match found {
        Found::Missed => ends.lost += 1,
        _ => ends.removed_came_back += 1,
    }
}

pub(crate) fn second<'a, R: Rig<'a>>(
    rig: &mut R,
    mut authority: ServingAuthority,
    left: Left,
    end: End,
) -> Ends {
    let storage = roomy();
    let generation = authority.session().generation().get();
    let [session, start, certified, last] = left.suffix;
    let suffix = Suffix {
        session,
        start,
        certified,
        end: last,
    };
    let record = ShardRecord {
        shard: authority.session().shard(),
        generation: ShardGeneration::new(generation).unwrap(),
        checkpoint: Some(left.captured.named),
        cut: 0,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..record()
    };
    let coverage = fenced(&[]);
    let source = WarmSource::new(&record, layout(), authority.session(), &coverage);
    authority.warm = source.map(Box::new);
    assert!(authority.warm.is_some(), "the record names the checkpoint");
    let mut volume = rig.attach(&storage, authority);
    let mut out = Vec::with_capacity(16);
    wait(R::PATIENCE, "the warm load", || {
        if volume.readiness().initializing() {
            rig.step(&mut volume, &mut out);
            out.clear();
        }
        (!volume.readiness().initializing()).then_some(())
    });
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Open,
        "the warm load commits: {:?}",
        volume.recovery_report().warm
    );
    live(&storage, &mut volume);
    let mut ends = Ends {
        ends: 1,
        ..Ends::default()
    };
    let mut reader = storage.register().unwrap();
    let mut held: Vec<(u64, u64)> = Vec::new();
    let mut pages: Vec<(u64, u8)> = Vec::new();
    let mut members: Vec<AllocationId> = Vec::new();
    for n in PLAIN.chain(RECORDED).chain(NEW) {
        let found = match lookup(&mut reader, &key(n), 4) {
            Err(LookupError::Missing) => Found::Missed,
            Err(other) => panic!("key {n}: {other:?}"),
            Ok(lease) => {
                let slot = lease.id().slot_index();
                let pool = storage.live_pool().unwrap();
                held.push(units(pool.records()[slot].locator()));
                if let Some(place) = pool.tail_places().get(slot) {
                    match pages.iter_mut().find(|(unit, _)| *unit == place.unit()) {
                        Some((_, rows)) => *rows += 1,
                        None => pages.push((place.unit(), 1)),
                    }
                    members.push(lease.id());
                }
                let (bytes, status) = read(rig, &mut volume, lease, &mut out);
                let version = match n {
                    _ if PLAIN.contains(&n) => (bytes == payload(n)).then_some(1),
                    _ => [1, 2]
                        .into_iter()
                        .find(|&version| bytes == body(n, version)),
                };
                match version.filter(|_| status == ReadStatus::Complete) {
                    Some(version) => Found::Version(version),
                    None => Found::OtherBytes,
                }
            }
        };
        judged_key(&mut ends, end, n, found);
    }
    assert_eq!(volume.report().pages_read, members.len() as u64);
    for (unit, rows) in &pages {
        let place = super::super::super::super::tail_page::TailPlace::new(*unit).unwrap();
        let counted = storage.pool().tail_units().read(place).0;
        ends.held_twice += u64::from(counted != *rows);
        held.push((*unit, unit + 1));
    }
    storage.readiness.opened();
    let mut claims = Vec::new();
    while let Ok(claim) = storage.reserve(Some(0), Some(100), &mut WorkBudget::new(1 << 20)) {
        held.push(units(claim.locator()));
        claims.push(claim);
    }
    assert!(
        !claims.is_empty(),
        "the pool has free units behind the load"
    );
    held.sort_unstable();
    let twice = held.windows(2).filter(|pair| pair[0].1 > pair[1].0).count();
    ends.held_twice += twice as u64;
    drop(claims);
    ends.held_twice += u64::from(judged(&storage).is_err());
    drop((reader, out));
    rig.close(volume);
    ends
}

#[test]
fn each_kill_and_a_stop_with_a_page_open_leave_whole_objects_or_misses_over_the_simulated_device() {
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let mut all = Ends::default();
    for (form, end) in [BlockWrite::Sealed, BlockWrite::Atomic]
        .into_iter()
        .flat_map(|form| End::ALL.map(|end| (form, end)))
    {
        let _one_block = (form == BlockWrite::Sealed).then(|| OneBlock::hold(form));
        let [arena, later] = [(); 2].map(|()| arena_on(TestPlatform::heap(4096)));
        let fault = match end {
            End::Stop => Fault::ControllerReset,
            _ => Fault::ProcessDeath,
        };
        let mut rig = Simulated::new(&arena, fault);
        let left = first(&mut rig, session(3, 2), end, |left| {
            assert_eq!(Left::parse(&left.line()), Some(*left));
        });
        let mut again = Simulated::new(&later, fault);
        again.media = rig.media.clone();
        let ends = second(&mut again, session(3, 3), left, end);
        assert_eq!(Ends::parse(&ends.line()), Some(ends));
        assert!(ends.held(), "{form:?} {end:?}: {}", ends.line());
        let read = (ends.own, ends.before + ends.missed);
        assert_eq!(
            read,
            if end == End::Stop { (19, 2) } else { (12, 9) },
            "{form:?} {end:?}"
        );
        let newest_remove_is_open = end == End::Answered;
        assert_eq!(ends.before > 0, newest_remove_is_open, "{end:?}: {ends:?}");
        all.add(ends);
    }
    assert_eq!((all.ends, all.keys), (8, 168));
}

fn session(generation: u64, attempt: u32) -> ServingAuthority {
    ServingAuthority::fixture_under(session_at(generation, attempt))
}

#[test]
fn the_judge_counts_each_fault_of_a_reopen() {
    let of = |end, n, found| {
        let mut ends = Ends {
            ends: 1,
            ..Ends::default()
        };
        judged_key(&mut ends, end, n, found);
        (ends.held(), ends)
    };
    use Found::{Missed, OtherBytes, Version};
    let (held, ends) = of(End::Between, 11, Version(1));
    assert_eq!(
        (held, ends.removed_came_back),
        (false, 1),
        "its REMOVE is durable"
    );
    let (held, ends) = of(End::FailedPage, 31, Version(1));
    assert_eq!(
        (held, ends.removed_came_back),
        (false, 1),
        "a failed page's fill"
    );
    let (held, ends) = of(End::Answered, 19, Version(1));
    assert_eq!(
        (held, ends.removed_came_back),
        (false, 1),
        "an invalidated key"
    );
    let (held, ends) = of(End::Stop, 31, Missed);
    assert_eq!((held, ends.lost), (false, 1), "a stop loses nothing");
    let (held, ends) = of(End::Between, 1, Missed);
    assert_eq!((held, ends.lost), (false, 1), "a recorded object");
    let (held, ends) = of(End::Between, 15, OtherBytes);
    assert_eq!((held, ends.other_bytes), (false, 1));
    for (end, n, found) in [
        (End::Answered, 11, Version(1)),
        (End::Answered, 11, Missed),
        (End::Stop, 11, Version(2)),
        (End::Between, 15, Version(1)),
    ] {
        assert!(of(end, n, found).0, "{end:?} {n} {found:?}");
    }
    assert!(!Ends::default().held(), "no end was read");
}
