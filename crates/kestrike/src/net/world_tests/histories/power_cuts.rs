//! The three `pc1` histories with a cut run a tenure over a sealed
//! metadata area, cut power to the simulated disk while a named write
//! waits, then reopen the media warm. `pc1-no-cut` reopens the media under
//! continuous power. `pc2-cache-hidden`, the control, hides the device's
//! cache, cuts after the owner closes and reads the load through a probe
//! over a copy of the media. `pc3-cache-reported` attaches a volume over
//! facts that report a cache and checks the attach's refusal.
//!
//! The power-cut obligation, record
//! `a-power-cut-loses-only-writes-no-flush-covered`, permits loss only for
//! writes outside flush coverage. The oracle's rules "a retained entry
//! outside every damage set was lost on host loss" and "a hit of a version
//! an acknowledged invalidation covered" judge each reopen.
//!
//! [`PROFILE`] states each history's record, point and end. Each power cut
//! uses the handle that received the history's writes.

use std::cell::Cell;

use crate::oracle::{KeyId, Outcome as Answer, Recorder, Script, Tenure, Verdict, check};
use crate::storage::device::sim::{CacheSetting, Captured, Delivery, Report, SimControl};
use crate::storage::device::{BlockWrite, CommandToken, DeriveRefusal, Operation, ProfileRefusal};
use crate::storage::volume_fixture::root_generations;
use crate::storage::{AttachError, IO_UNIT, MetadataOutcome, Storage};

use super::warm_loads::{
    Advanced, BODY, CUT, KEPT, KEY_2, KEY_3, LOADED_OPEN, LOOKED_UP, LOST, OWNER_CLOSED,
    PAGES_FENCED, PASS_PUBLISHED, PASS_STARTED, PROBED, RELAUNCHED, SUFFIX_LANDED, SUFFIX_OPENED,
    advance, arm_warm, bumped, close_first, fence_pages, fill_2, fill_3, hold as hold_entry,
    judged as judged_restart, look_ready, look_up, mark_landed, one, open_tenure_suffix,
    pass_ready, publish_2, publish_3, publish_pass, relaunch_warm, relaunchable, resident_unit,
    start_pass, suffix_landed, warm_state, write,
};
use super::*;

const SEALED: &str = "the volume's metadata area is sealed";
const INVALIDATED: &str = "an INVALIDATE of key 1 acknowledged";
const SECOND_STARTED: &str = "a second capture pass started";
const OTHER_SLOT: &str = "the second pass staged outside the named slot";
const FIRST_NAMED: &str = "the record still names the first checkpoint";
const CAPTURED: &str = "the device capture held every event";
const COVERED: &str = "the successor's coverage excludes key 1";
const NAMED: &str = "the cut caught the named write before it executed";
const ONLY_WAITING: &str = "the cut changed only writes that waited";
const DROPPED: &str = "the cut left no command on the device";
const HONEST: &str = "the cut was tagged honest";
const LYING: &str = "the cut was tagged lying";
const ACKED_CHANGED: &str = "the cut changed a sector of an acknowledged write";
const HIDDEN: &str = "the device hides its cache";
const IMAGE_OLD: &str = "the named block read its old image";
const IMAGE_NEW: &str = "the named block read its new image";
const IMAGE_TORN: &str = "the named block read its row";
const ROOT_INVALID: &str = "the torn root slot read root-invalid";
const TAIL: &str = "the torn block ended the suffix before key 3";
const KEY_1_UNSERVED: &str = "the invalidated key 1 was not served";
const PROBE_REFUSED: &str = "the probe's load was refused";
const REFUSED: &str = "the attach refused VolatileWriteCache";
const NO_COMMAND: &str = "the refused attach sent no device command";

const REOPEN: crate::oracle::Hypothesis = crate::oracle::Hypothesis("power-cut-reopen");

/// A cut step waits at most `CUT_WAITS` visits for its named write.
const CUT_WAITS: u32 = 256;

const HIDDEN_JOURNAL: usize = 16 << 20;

#[derive(Default)]
pub(super) struct Cuts {
    waits: u32,
    first: Option<crate::failover::records::NamedCheckpoint>,
}

thread_local! {
    /// Whether the last cut left whole old and whole new sectors of its named block.
    static MIXED: Cell<bool> = const { Cell::new(false) };
    static IMAGE: Cell<Option<&'static str>> = const { Cell::new(None) };
}

fn cuts<'w>(world: &'w mut Mixed<'_, '_, '_>) -> &'w mut Cuts {
    world.history.cuts.get_or_insert_with(Box::default)
}

fn arm_sealed(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    MIXED.set(false);
    IMAGE.set(None);
    world.history.cuts = Some(Box::default());
    let sealed = world.storage().block_write() == Some(BlockWrite::Sealed);
    if premised(world, sealed, SEALED) == 0 {
        return 0;
    }
    arm_warm(world, now)
}

fn hide_cache(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.control.set_cache(CacheSetting {
        delivery: Delivery::Hidden,
        journal_bytes: HIDDEN_JOURNAL,
        cost: 0,
    });
    mark(world, HIDDEN)
}

fn invalidate_1(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let entry = (key(1), one(0));
    let acked = hold_entry(world, entry) && write(world, now).is_some_and(|acked| acked == [entry]);
    premised(world, acked, INVALIDATED)
}

fn halt(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    world.scene.control.set_halted(true);
    1
}

fn start_second(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let read = warm_state(world).read.as_ref();
    let first = read.and_then(|read| read.value().checkpoint);
    cuts(world).first = first;
    match start_pass(world, now) {
        0 => 0,
        _ => mark(world, SECOND_STARTED),
    }
}

fn waiting_write(control: &SimControl, start: u64) -> Option<CommandToken> {
    let held = control.held();
    let waits = |token: CommandToken| {
        (held.iter()).any(|command| command.token == token && !command.moved && !command.posted)
    };
    let capture = control.capture();
    capture.events.iter().rev().find_map(|event| match *event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } if device.start() == start && waits(token) => Some(token),
        _ => None,
    })
}

fn waiting_metadata(
    control: &SimControl,
    layout: &crate::failover::records::Layout,
) -> Option<(CommandToken, u64)> {
    let slots = u64::from(layout.slots) * u64::from(layout.slot_units);
    let first = crate::failover::records::FIRST_SLOT_UNIT + slots;
    let delta = first * IO_UNIT as u64..layout.units * IO_UNIT as u64;
    let capture = control.capture();
    let mut writes = capture.events.iter().filter_map(|event| match *event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } if delta.contains(&device.start()) => Some((token, device.start())),
        _ => None,
    });
    writes.find(|&(token, start)| waiting_write(control, start) == Some(token))
}

type Caught = ([bool; 2], Report, [Vec<u8>; 3]);

fn waiting_spans(control: &SimControl) -> Vec<(usize, usize)> {
    let capture = control.capture();
    let span = |of: CommandToken| {
        capture.events.iter().rev().find_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } if token == of => Some((device.start() as usize, device.end() as usize)),
            _ => None,
        })
    };
    let waits = |command: &crate::storage::device::sim::HeldCommand| {
        command.operation == Operation::Write && !command.moved && !command.posted
    };
    let held = control.held();
    (held.iter().filter(|command| waits(command)))
        .filter_map(|command| span(command.token))
        .collect()
}

fn cut_waiting(
    control: &SimControl,
    (token, start): (CommandToken, u64),
    seed: u64,
) -> Option<Caught> {
    let new = control.submitted(token)?;
    let span = start as usize..start as usize + new.len();
    let waiting = waiting_spans(control);
    let media = control.shared_media();
    let before = media.borrow().clone();
    let cut = control.cut(seed);
    let media = media.borrow();
    let waited = |at: usize| waiting.iter().any(|&(from, to)| from <= at && at < to);
    let mut sectors = before.chunks(512).zip(media.chunks(512)).enumerate();
    let only = sectors.all(|(sector, (old, new))| old == new || waited(sector * 512));
    let dropped = control.pending() == 0 && control.held().is_empty();
    let old = before[span.clone()].to_vec();
    let after = media[span].to_vec();
    Some(([only, dropped], cut.report, [old, new, after]))
}

fn image([old, new, after]: &[Vec<u8>; 3]) -> &'static str {
    if after == new {
        return IMAGE_NEW;
    }
    if after == old {
        return IMAGE_OLD;
    }
    let mut sectors = after.chunks(512).zip(old.chunks(512)).zip(new.chunks(512));
    MIXED.set(sectors.all(|((after, old), new)| after == old || after == new));
    IMAGE_TORN
}

fn record_cut(world: &mut Mixed<'_, '_, '_>, cut: Option<Caught>) -> u64 {
    let Some(([only, dropped], report, images)) = cut else {
        return premised(world, false, NAMED);
    };
    mark(world, NAMED);
    if premised(world, only, ONLY_WAITING) == 0 || premised(world, dropped, DROPPED) == 0 {
        return 0;
    }
    let read = image(&images);
    IMAGE.set(Some(read));
    mark(world, read);
    let tag = match report {
        Report::Honest => HONEST,
        Report::Lying => LYING,
    };
    mark(world, tag)
}

fn complete(world: &mut Mixed<'_, '_, '_>) -> bool {
    let overflow = world.scene.control.capture().overflow;
    !overflow || premised(world, false, CAPTURED) != 0
}

fn abandon_pass(world: &mut Mixed<'_, '_, '_>) {
    let warm = warm_state(world);
    let staged = warm.pass.take().and_then(|mut pass| pass.staged.take());
    if let Some(stage) = staged {
        stage.abandon(&mut warm.possible);
    }
}

fn waited(world: &mut Mixed<'_, '_, '_>) -> u64 {
    let state = cuts(world);
    state.waits = state.waits.saturating_add(1);
    if state.waits < CUT_WAITS {
        return STAY;
    }
    premised(world, false, NAMED)
}

fn cut_unit(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !complete(world) {
        return 0;
    }
    let warm = warm_state(world);
    let named = warm.possible.slots().first().copied();
    let staged = warm.pass.as_ref().and_then(|pass| pass.staged.as_ref());
    let slot = staged.map(|stage| stage.slot());
    let start = slot.and_then(|slot| warm.layout.prefix_unit(slot, 0));
    let start = start.map(|unit| unit * IO_UNIT as u64);
    let control = world.scene.control.clone();
    if let Some(start) = start
        && let Some(token) = waiting_write(&control, start)
    {
        if premised(world, slot.is_some() && slot != named, OTHER_SLOT) == 0 {
            return 0;
        }
        let cut = cut_waiting(&control, (token, start), world.profile.root);
        abandon_pass(world);
        return record_cut(world, cut);
    }
    match advance(world, now) {
        Advanced::Waiting => waited(world),
        _ => premised(world, false, NAMED),
    }
}

fn cut_block(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    if !complete(world) {
        return 0;
    }
    let control = world.scene.control.clone();
    let layout = warm_state(world).layout;
    let Some((token, start)) = waiting_metadata(&control, &layout) else {
        world.owner_due = now;
        return waited(world);
    };
    let cut = cut_waiting(&control, (token, start), world.profile.root);
    record_cut(world, cut)
}

fn publish_3_halted(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    world.scene.control.set_halted(true);
    publish_3(world, now)
}

fn between(
    media: &crate::storage::device::sim::Media,
    session: crate::storage::Session,
    seed: u64,
) -> Option<(u64, Caught)> {
    use crate::storage::owner_fixture::arena;
    let storage = super::super::Geometry::SealedWarm.storage();
    let buffers = arena(8);
    let authority = crate::storage::ServingAuthority::fixture_under(session);
    let attached =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, media, authority);
    let (mut volume, control) = attached.ok()?;
    let roots = [0, IO_UNIT as u64];
    let mut out = Vec::with_capacity(16);
    let mut found = None;
    for _ in 0..1024 {
        if control.capture().overflow {
            return None;
        }
        found = (roots.iter()).find_map(|&at| waiting_write(&control, at).map(|token| (token, at)));
        if found.is_some() || volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    let (token, start) = found?;
    let cut = cut_waiting(&control, (token, start), seed)?;
    drop(volume);
    Some((start, cut))
}

fn cut_root(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((_, session)) = bumped(world) else {
        return premised(world, false, NAMED);
    };
    let media = world.scene.control.shared_media();
    let Some((start, cut)) = between(&media, session, world.profile.root) else {
        return premised(world, false, NAMED);
    };
    if record_cut(world, Some(cut)) == 0 {
        return 0;
    }
    if !world.history.marks.contains(&IMAGE_TORN) {
        return 1;
    }
    let slot = (start / IO_UNIT as u64) as usize;
    let invalid = root_generations(&media, IO_UNIT as u32)[slot].is_none();
    premised(world, invalid, ROOT_INVALID)
}

fn acknowledged(control: &SimControl) -> Vec<(u64, u64)> {
    use crate::storage::device::Classification;
    let mut submitted = Vec::new();
    let mut acked = Vec::new();
    for event in control.capture().events {
        match event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } => submitted.push((token, device)),
            Captured::Delivered { token, status } => {
                let Some(at) = submitted.iter().rposition(|&(of, _)| of == token) else {
                    continue;
                };
                let (_, device) = submitted.swap_remove(at);
                if status.classify(device.byte_len()) == Classification::Success {
                    acked.push((device.start(), device.end()));
                }
            }
            _ => {}
        }
    }
    acked
}

fn cut_hidden(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    if !complete(world) {
        return 0;
    }
    let control = world.scene.control.clone();
    let acked = acknowledged(&control);
    let cut = control.cut(world.profile.root);
    let lying = cut.report == Report::Lying;
    let changed = (cut.sectors.iter())
        .any(|&sector| (acked.iter()).any(|&(start, end)| start <= sector && sector < end));
    if premised(world, lying, LYING) == 0 {
        return 0;
    }
    premised(world, changed, ACKED_CHANGED)
}

fn probe_hidden(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let Some((record, session)) = bumped(world) else {
        return premised(world, false, PROBED);
    };
    let warm = warm_state(world);
    let layout = warm.layout;
    let store = warm.records.clone();
    let keys: Vec<u8> = warm.published.iter().map(|row| row.0).collect();
    let fencing = super::covered_successors::fenced_pages(&store, &session);
    let covered =
        fencing.is_some_and(|fencing| !fencing.admits(&key(1), crate::storage::CacheVersion(0)));
    if premised(world, covered, COVERED) == 0 {
        return 0;
    }
    let resident = |storage: &Storage<TestPlatform>| {
        let held = |&&n: &&u8| resident_unit(storage, n).is_some();
        keys.iter().filter(held).copied().collect::<Vec<_>>()
    };
    let probed = world.probe_warm((&record, layout, session), resident);
    let resident = match probed {
        Some(Ok(resident)) => resident,
        Some(Err(MetadataOutcome::Unloadable(_))) => {
            mark(world, PROBE_REFUSED);
            Vec::new()
        }
        Some(Err(_)) | None => return premised(world, false, PROBED),
    };
    warm_state(world).probed = Some(resident);
    mark(world, PROBED)
}

fn attach_reported(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    use crate::storage::device::identify_fixture::{HDD_CD02, facts_sized};
    use crate::storage::owner_fixture::arena;
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::volume_fixture::{DEPTH, TICK, config_for};
    let config = crate::storage::device::sim::SimConfig {
        max_transfer: HDD_CD02.limits.command,
        ..config_for(7)
    };
    let facts = facts_sized(HDD_CD02, config.capacity / 512);
    let media = crate::storage::device::sim::media(config.capacity);
    let (disk, control) = crate::storage::device::sim::sim_attached(config, media, facts);
    let storage = super::super::Geometry::SealedWarm.storage();
    let buffers = arena(8);
    let calls = control.driver_calls();
    let attached = crate::storage::Volume::attach(
        &storage,
        &buffers,
        disk,
        ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut crate::storage::EngineBudget::new(1 << 25),
    );
    let refused = matches!(
        attached,
        Err((
            AttachError::Profile(DeriveRefusal::Ineligible(
                ProfileRefusal::VolatileWriteCache
            )),
            _
        ))
    );
    let sent = control.driver_calls() - calls;
    drop(attached);
    if premised(world, refused, REFUSED) == 0 {
        return 0;
    }
    premised(world, sent == 0, NO_COMMAND)
}

/// Either `SUFFIX_LANDED` or `IMAGE_NEW` suffices as capture evidence for key 3. For keys other than key 1, a probe establishes restoration from residency alone; an unprobed reopen requires both a lookup hit and a resident unit.
fn judge_cut(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let marks = &world.history.marks;
    let landed = marks.contains(&SUFFIX_LANDED) || marks.contains(&IMAGE_NEW);
    let torn = marks.contains(&IMAGE_TORN) && marks.contains(&KEY_3);
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    if warm.probed.is_none() {
        let fencing = world.scene.owner.coverage_mut();
        let covered = fencing
            .is_some_and(|fencing| !fencing.admits(&key(1), crate::storage::CacheVersion(0)));
        if premised(world, covered, COVERED) == 0 {
            return 0;
        }
    }
    let first = world.history.cuts.as_ref().and_then(|cuts| cuts.first);
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let named = warm.read.as_ref().and_then(|read| read.value().checkpoint);
    if first.is_some() && premised(world, named == first, FIRST_NAMED) == 0 {
        return 0;
    }
    let storage = world.storage();
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let probed = warm.probed.as_ref();
    let served = |n: u8| probed.is_none() && warm.served.contains(&n);
    let resident = |n: u8| match probed {
        Some(resident) => resident.contains(&n),
        None => resident_unit(storage, n).is_some(),
    };
    let restored = |n: u8| resident(n) && (probed.is_some() || served(n));
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let (unserved, served_3) = (probed.is_none() && !served(1), served(3));
    let mut kept = false;
    let mut ended = None;
    for &(n, label, unit) in &warm.published {
        let mut rows = Script::new();
        rows.publish_sized(KeyId(n), label, 0, BODY);
        if n == 1 {
            rows.invalidate(KeyId(n), Answer::Acknowledged);
        }
        if n == 2 || (n == 3 && landed) {
            rows.captured(REOPEN, (KeyId(n), label), CUT, (0, unit as u32));
        }
        rows.activate(REOPEN, Some(tenure), Some(CUT));
        rows.in_tenure(Some(tenure));
        if (n == 1 && resident(n)) || (n != 1 && restored(n)) {
            rows.restore(KeyId(n), label, CUT);
        }
        if served(n) {
            let op = rows.lookup(KeyId(n), Answer::Hit, Some(label));
            let bytes = Recorder::content(KeyId(n), label, 0, BODY);
            rows.deliver_sized(op, KeyId(n), label, (0, BODY), Answer::Complete, bytes);
        } else if probed.is_none() {
            rows.lookup(KeyId(n), Answer::Missing, None);
        }
        let verdict = check(&rows.finish());
        match verdict {
            Verdict::Pass(_) => kept |= verdict.satisfies(&[Obligation::Restart]),
            Verdict::Violation(_) | Verdict::Inconclusive(_) => {
                ended = Some(verdict.violated());
                break;
            }
        }
    }
    if unserved {
        mark(world, KEY_1_UNSERVED);
    }
    if torn && premised(world, !served_3, TAIL) == 0 {
        return 0;
    }
    judged_restart(world, ended.or((!kept).then_some(None)))
}

const ARM: Step = step("arm", always, arm_sealed);

const TENURE: [Step; 6] = [
    step("fence-pages", always, fence_pages),
    step("invalidate-1", always, invalidate_1),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
];

const RECORD: [Step; 7] = joined([ARM], TENURE);

const CAPTURED_1: [Step; 6] = [
    ARM,
    step("fence-pages", always, fence_pages),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
];

const LANDED_3: [Step; 5] = [
    step("open-suffix", always, open_tenure_suffix),
    step("fill-3", always, fill_3),
    step("publish-3", fill_written, publish_3),
    step("suffix-landed", suffix_landed, mark_landed),
    step("close-owner", always, close_first),
];

const REOPENED: [Step; 4] = [
    step("relaunch", relaunchable, relaunch_warm),
    step("look-up", look_ready, look_up),
    step("judge-cut", always, judge_cut),
    JUDGE,
];

const PC1_ROOT: [Step; 13] = joined(
    RECORD,
    joined::<2, 4, 6>(
        [
            step("close-owner", always, close_first),
            step("cut-root", relaunchable, cut_root),
        ],
        REOPENED,
    ),
);

const PC1_UNIT: [Step; 15] = joined(
    RECORD,
    joined::<4, 4, 8>(
        [
            step("halt", always, halt),
            step("start-pass-2", always, start_second),
            step("cut-unit", pass_ready, cut_unit),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC1_BLOCK: [Step; 16] = joined(
    CAPTURED_1,
    joined::<6, 4, 10>(
        [
            step("open-suffix", always, open_tenure_suffix),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3_halted),
            step("invalidate-1", always, invalidate_1),
            step("cut-block", always, cut_block),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC1_NO_CUT: [Step; 16] = joined(
    CAPTURED_1,
    joined::<6, 4, 10>(
        [
            step("open-suffix", always, open_tenure_suffix),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3),
            step("invalidate-1", always, invalidate_1),
            step("suffix-landed", suffix_landed, mark_landed),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC2_HIDDEN: [Step; 17] = joined(
    joined::<2, 6, 8>(
        [ARM, step("hide-cache", device_drained, hide_cache)],
        TENURE,
    ),
    joined::<5, 4, 9>(
        LANDED_3,
        [
            step("cut-hidden", relaunchable, cut_hidden),
            step("probe", relaunchable, probe_hidden),
            step("judge-cut", always, judge_cut),
            JUDGE,
        ],
    ),
);

const PC3_REPORTED: [Step; 2] = [step("attach-reported", always, attach_reported), JUDGE];

const PC1_ROOT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    OWNER_CLOSED,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_UNIT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SECOND_STARTED,
    OTHER_SLOT,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    FIRST_NAMED,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_BLOCK_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    NAMED,
    ONLY_WAITING,
    DROPPED,
    HONEST,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC1_NO_CUT_WITNESSES: &[&str] = &[
    SEALED,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
    COVERED,
    KEPT,
];

const PC2_WITNESSES: &[&str] = &[
    SEALED,
    HIDDEN,
    PAGES_FENCED,
    INVALIDATED,
    KEY_2,
    PASS_STARTED,
    PASS_PUBLISHED,
    SUFFIX_OPENED,
    KEY_3,
    SUFFIX_LANDED,
    OWNER_CLOSED,
    LYING,
    ACKED_CHANGED,
    COVERED,
    PROBED,
    KEPT,
];

const PC2_PREMISE: &[&str] = &[HIDDEN, LYING, ACKED_CHANGED, COVERED, PROBED];

const PC3_WITNESSES: &[&str] = &[REFUSED, NO_COMMAND];

const JUDGED: &[Obligation] = &[Obligation::Restart];

pub(super) const CHECKS: [(&str, Obligation); 1] = [(REFUSED, Obligation::Restart)];

const fn sealed(
    name: &'static str,
    script: &'static [Step],
    witnesses: &'static [&'static str],
    expect: Expect,
) -> History {
    History {
        geometry: super::super::Geometry::SealedWarm,
        ..relaunching(history(name, script, witnesses, JUDGED, expect), 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) name: &'static str,
    pub(super) record: &'static str,
    /// Each mark must appear in `history.witnesses` or `history.premise`.
    pub(super) marks: &'static [&'static str],
    pub(super) point: Option<&'static str>,
    pub(super) end: Expect,
}

const LOST_ENTRY: Expect = Expect::Violation(Obligation::Restart, LOST);

pub(super) const PROFILE: [Row; 6] = [
    Row {
        name: "pc1-root",
        record: "no cache, sealed area; key 2 published, one checkpoint, key 1's INVALIDATE acknowledged",
        marks: &[SEALED, INVALIDATED, KEY_2, PASS_PUBLISHED, HONEST],
        point: Some("cut-root"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-unit",
        record: "the same",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            HONEST,
            SECOND_STARTED,
        ],
        point: Some("cut-unit"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-block",
        record: "the same, the suffix open",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            HONEST,
            SUFFIX_OPENED,
            KEY_3,
        ],
        point: Some("cut-block"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-no-cut",
        record: "the same, the suffix open",
        marks: &[
            SEALED,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            SUFFIX_OPENED,
            KEY_3,
            SUFFIX_LANDED,
        ],
        point: None,
        end: Expect::Pass,
    },
    Row {
        name: "pc2-cache-hidden",
        record: "a hiding device, sealed area; the same, the second fill acknowledged",
        marks: &[
            SEALED,
            HIDDEN,
            INVALIDATED,
            KEY_2,
            PASS_PUBLISHED,
            KEY_3,
            SUFFIX_LANDED,
            LYING,
        ],
        point: Some("cut-hidden"),
        end: LOST_ENTRY,
    },
    Row {
        name: "pc3-cache-reported",
        record: "the fixture facts of 1d0f:cd02",
        marks: &[REFUSED, NO_COMMAND],
        point: Some("attach-reported"),
        end: Expect::Pass,
    },
];

pub(super) const POWER_CUTS: [History; 6] = [
    sealed("pc1-root", &PC1_ROOT, PC1_ROOT_WITNESSES, Expect::Pass),
    sealed("pc1-unit", &PC1_UNIT, PC1_UNIT_WITNESSES, Expect::Pass),
    sealed("pc1-block", &PC1_BLOCK, PC1_BLOCK_WITNESSES, Expect::Pass),
    sealed(
        "pc1-no-cut",
        &PC1_NO_CUT,
        PC1_NO_CUT_WITNESSES,
        Expect::Pass,
    ),
    control(
        sealed("pc2-cache-hidden", &PC2_HIDDEN, PC2_WITNESSES, LOST_ENTRY),
        PC2_PREMISE,
    ),
    relaunching(
        sealed(
            "pc3-cache-reported",
            &PC3_REPORTED,
            PC3_WITNESSES,
            Expect::Pass,
        ),
        0,
    ),
];

fn differs(history: &History, row: &Row) -> Option<String> {
    let witnessed =
        |mark: &&str| history.witnesses.contains(mark) || history.premise.contains(mark);
    if let Some(mark) = row.marks.iter().find(|mark| !witnessed(mark)) {
        return Some(format!(
            "{} witnesses no mark {mark:?} of its record",
            row.name
        ));
    }
    let cutting = |step: &&Step| step.name.starts_with("cut-") || step.name == "attach-reported";
    let points: Vec<_> = history
        .script
        .iter()
        .filter(cutting)
        .map(|step| step.name)
        .collect();
    let expected: Vec<_> = row.point.into_iter().collect();
    if history.name != row.name {
        return Some(format!(
            "{} stands in the row of {}",
            history.name, row.name
        ));
    }
    if history.expect != row.end {
        return Some(format!(
            "{} ends {:?}, its row {:?}",
            row.name, history.expect, row.end
        ));
    }
    if history.geometry != super::super::Geometry::SealedWarm {
        return Some(format!("{} runs under {:?}", row.name, history.geometry));
    }
    if points != expected {
        return Some(format!(
            "{} cuts at {points:?}, its row at {expected:?}",
            row.name
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use crate::oracle::Obligation;

    use super::super::super::{Geometry, LIMITS, mixed_run, sites_for};
    use super::super::tests::{ends_as_declared_at, first_failure};
    use super::super::{Expect, Failure, History, Mixed, Step, every, named, replaced, step};
    use super::{
        ACKED_CHANGED, CAPTURED, IMAGE, IMAGE_TORN, LOADED_OPEN, MIXED, MetadataOutcome, PC1_BLOCK,
        PC1_NO_CUT, PC2_HIDDEN, POWER_CUTS, PROFILE, RELAUNCHED, bumped, cut_hidden, differs,
        hide_cache, premised, publish_3_halted, relaunchable, warm_state,
    };

    /// In `pc1-root`, a cut at root 66 leaves the sealed root slot with both whole old sectors and whole new sectors.
    const ROOTS: [u64; 18] = [
        1,
        2,
        3,
        5,
        8,
        13,
        21,
        34,
        66,
        140,
        144,
        233,
        377,
        462,
        610,
        3775,
        7173,
        4_302_617_955_180_736_441,
    ];

    const CONTROL_ROOTS: [u64; 3] = [1, 2, 4_302_617_955_180_736_441];

    fn listed(name: &str) -> &'static History {
        POWER_CUTS
            .iter()
            .find(|history| history.name == name)
            .expect(name)
    }

    #[test]
    fn the_registered_histories_follow_the_power_cut_profile() {
        assert_eq!(POWER_CUTS.len(), PROFILE.len());
        for row in &PROFILE {
            let registered: Vec<_> = every().filter(|history| history.name == row.name).collect();
            assert_eq!(registered.len(), 1, "{} is registered once", row.name);
            assert_eq!(differs(registered[0], row), None);
        }
    }

    #[test]
    fn a_history_that_differs_from_its_row_fails_the_profile_check() {
        let passing = History {
            expect: Expect::Pass,
            ..POWER_CUTS[4]
        };
        let uncut = History {
            script: &PC1_NO_CUT,
            ..POWER_CUTS[0]
        };
        let unsealed = History {
            geometry: Geometry::Warm,
            ..POWER_CUTS[1]
        };
        let unwitnessed = History {
            witnesses: &[],
            premise: &[],
            ..POWER_CUTS[2]
        };
        let renamed = History {
            name: "pc1-other",
            ..POWER_CUTS[0]
        };
        let altered = [
            (passing, &PROFILE[4], "ends"),
            (uncut, &PROFILE[0], "cuts at"),
            (unsealed, &PROFILE[1], "runs under"),
            (renamed, &PROFILE[0], "stands in the row of"),
            (
                History { ..POWER_CUTS[2] },
                &PROFILE[3],
                "witnesses no mark",
            ),
            (unwitnessed, &PROFILE[2], "witnesses no mark"),
        ];
        for (history, row, reason) in &altered {
            let differed = differs(history, row);
            assert!(
                differed.as_ref().is_some_and(|why| why.contains(reason)),
                "{} against {}: {differed:?}",
                history.name,
                row.name
            );
        }
    }

    #[test]
    fn every_cut_history_ends_as_declared_under_its_pinned_roots() {
        for name in ["pc1-root", "pc1-unit", "pc1-block"] {
            let mut neither = 0;
            for root in ROOTS {
                ends_as_declared_at(listed(name), root);
                assert_eq!(IMAGE.get(), Some(IMAGE_TORN), "{name} at {root}");
                neither += usize::from(!MIXED.get());
            }
            assert!(
                neither > 0,
                "{name}: a pinned root leaves a sector of neither write"
            );
        }
    }

    #[test]
    fn the_hiding_control_fails_through_the_lost_entry_rule_under_its_pinned_roots() {
        let control = listed("pc2-cache-hidden");
        assert!(!control.premise.is_empty());
        let lost = "a retained entry outside every damage set was lost on host loss";
        for root in CONTROL_ROOTS {
            let failed = first_failure(control.name, root);
            assert!(
                failed == Some(Failure::Violation(Obligation::Restart, lost)),
                "pc2-cache-hidden at {root} did not fail through the restart rule"
            );
            ends_as_declared_at(control, root);
        }
    }

    fn ended_under(script: &'static [Step], name: &str, root: u64) -> Option<Failure> {
        let (profile, mut plan, goal) = named(name, root).expect("the registered history");
        plan.script = script;
        let chooser = profile.recorder(&sites_for(&plan));
        mixed_run(chooser, &profile, plan, goal, LIMITS, &mut ()).1
    }

    fn hide_then_cut(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        hide_cache(world, now);
        cut_hidden(world, now)
    }

    const SPARED: [Step; 17] = replaced(
        replaced(
            PC2_HIDDEN,
            "hide-cache",
            step(
                "hide-cache",
                super::super::always,
                super::super::removed_step,
            ),
        ),
        "cut-hidden",
        step("cut-hidden", relaunchable, hide_then_cut),
    );

    #[test]
    fn a_hidden_cut_that_changes_no_acknowledged_sector_ends_unsuccessful() {
        for root in CONTROL_ROOTS {
            assert_eq!(
                ended_under(&SPARED, "pc2-cache-hidden", root),
                Some(Failure::Unsuccessful(ACKED_CHANGED)),
                "at {root}"
            );
        }
    }

    fn overflow_then_publish(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        world.scene.control.set_capture_bound(0);
        publish_3_halted(world, now)
    }

    const OVERFLOWED: [Step; 16] = replaced(
        PC1_BLOCK,
        "publish-3",
        step(
            "publish-3",
            super::super::fill_written,
            overflow_then_publish,
        ),
    );

    #[test]
    fn a_cut_over_an_overflowed_capture_ends_unsuccessful_under_its_capture() {
        for root in CONTROL_ROOTS {
            let failed = ended_under(&OVERFLOWED, "pc1-block", root);
            assert_eq!(failed, Some(Failure::Unsuccessful(CAPTURED)), "at {root}");
        }
    }

    fn relaunch_uncovered(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
        let layout = warm_state(world).layout;
        let store = warm_state(world).records.clone();
        let bumped = bumped(world);
        let fenced = bumped.and_then(|(record, session)| {
            let fencing = super::super::covered_successors::fenced_pages(&store, &session)?;
            Some((record, session, fencing))
        });
        let Some((record, session, fencing)) = fenced else {
            return premised(world, false, RELAUNCHED);
        };
        let loaded = world.relaunch_warm(now, (&record, layout, session), None);
        if premised(world, loaded == MetadataOutcome::Open, LOADED_OPEN) == 0 {
            return 0;
        }
        let installed = world.scene.owner.install_coverage(fencing).is_ok();
        premised(world, installed, RELAUNCHED)
    }

    const UNCOVERED: [Step; 16] = replaced(
        PC1_BLOCK,
        "relaunch",
        step("relaunch", relaunchable, relaunch_uncovered),
    );

    #[test]
    fn a_reopen_that_restores_the_invalidated_key_fails_through_the_covered_restore_rule() {
        let covered = "a recorded restore of a covered version";
        for root in CONTROL_ROOTS {
            assert_eq!(
                ended_under(&UNCOVERED, "pc1-block", root),
                Some(Failure::Violation(Obligation::History, covered)),
                "at {root}"
            );
        }
    }

    #[test]
    fn the_sibling_and_the_reported_cache_end_as_declared() {
        for name in ["pc1-no-cut", "pc3-cache-reported"] {
            for root in CONTROL_ROOTS {
                ends_as_declared_at(listed(name), root);
            }
        }
    }

    #[test]
    fn a_pinned_root_tears_a_sealed_root_into_whole_old_and_whole_new_sectors() {
        ends_as_declared_at(listed("pc1-root"), 66);
        assert!(
            MIXED.get(),
            "root 66 leaves whole old and whole new sectors"
        );
        assert_eq!(IMAGE.get(), Some(IMAGE_TORN));
    }
}
