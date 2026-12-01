//! Each history runs a tenure over a sealed metadata area, cuts power to
//! the simulated disk while a named write waits, then reopens the media
//! warm.
//!
//! The power-cut obligation, record
//! `a-power-cut-loses-only-writes-no-flush-covered`, permits loss only for
//! writes outside flush coverage. The oracle's rules "a retained entry
//! outside every damage set was lost on host loss" and "a hit of a version
//! an acknowledged invalidation covered" judge each reopen.
//!
//! [`PROFILE`] states each history's record, point and end. Each history
//! cuts power through the handle that received its writes.

use std::cell::Cell;

use crate::oracle::{KeyId, Outcome as Answer, Recorder, Script, Tenure, Verdict, check};
use crate::storage::device::sim::{CacheSetting, Captured, Delivery, Report, SimControl};
use crate::storage::device::{BlockWrite, CommandToken, DeriveRefusal, Operation, ProfileRefusal};
use crate::storage::volume_fixture::root_generations;
use crate::storage::{AttachError, IO_UNIT, MetadataOutcome, Storage};

use super::warm_loads::{
    Advanced, BODY, CUT, KEPT, LOADED_OPEN, LOOKED_UP, LOST, OWNER_CLOSED, PAGES_FENCED,
    PASS_PUBLISHED, PASS_STARTED, PROBED, RELAUNCHED, SUFFIX_LANDED, SUFFIX_OPENED, advance,
    arm_warm, bumped, close_first, fence_pages, fill_2, fill_3, hold as hold_entry,
    judged as judged_restart, look_ready, look_up, mark_landed, one, open_tenure_suffix,
    pass_ready, publish_2, publish_3, publish_pass, relaunch_warm, relaunchable, resident_unit,
    start_pass, suffix_landed, warm_state, write,
};
use super::*;

const SEALED: &str = "the volume's metadata area is sealed";
const KEY_2: &str = "key 2 published";
const KEY_3: &str = "key 3 published";
const INVALIDATED: &str = "an INVALIDATE of key 1 acknowledged";
const SECOND_STARTED: &str = "a second capture pass started";
const NAMED: &str = "the cut caught the named write before it executed";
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
    /// The named write's device start, its bytes before the cut and its own bytes.
    named: Option<(u64, Vec<u8>, Vec<u8>)>,
    sectors: Vec<u64>,
    waits: u32,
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

fn idle(world: &Mixed<'_, '_, '_>, _: u64) -> bool {
    world.scene.control.outstanding() == 0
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

fn waiting_metadata(control: &SimControl) -> Option<(CommandToken, u64)> {
    let prefix = crate::storage::owner_fixture::PREFIX_UNITS * IO_UNIT as u64;
    let capture = control.capture();
    let mut writes = capture.events.iter().filter_map(|event| match *event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } if device.start() < prefix => Some((token, device.start())),
        _ => None,
    });
    writes.find(|&(token, start)| waiting_write(control, start) == Some(token))
}

type Caught = (Vec<u64>, Report, [Vec<u8>; 3]);

fn cut_waiting(
    control: &SimControl,
    (token, start): (CommandToken, u64),
    seed: u64,
) -> Option<Caught> {
    let new = control.submitted(token)?;
    let span = start as usize..start as usize + new.len();
    let media = control.shared_media();
    let old = media.borrow()[span.clone()].to_vec();
    let _ = control.try_hold(token);
    let cut = control.cut(seed);
    let after = media.borrow()[span].to_vec();
    Some((cut.sectors, cut.report, [old, new, after]))
}

fn image([old, new, after]: &[Vec<u8>; 3]) -> &'static str {
    if after == new {
        return IMAGE_NEW;
    }
    if after == old {
        return IMAGE_OLD;
    }
    let sectors = |bytes: &[u8]| bytes.chunks(512).map(<[u8]>::to_vec).collect::<Vec<_>>();
    let (old, new, after) = (sectors(old), sectors(new), sectors(after));
    let whole = (0..after.len()).all(|at| after[at] == old[at] || after[at] == new[at]);
    MIXED.set(whole);
    IMAGE_TORN
}

fn record_cut(world: &mut Mixed<'_, '_, '_>, start: u64, cut: Option<Caught>) -> u64 {
    let Some((sectors, report, images)) = cut else {
        return premised(world, false, NAMED);
    };
    mark(world, NAMED);
    let read = image(&images);
    IMAGE.set(Some(read));
    mark(world, read);
    let [old, new, _] = images;
    let state = cuts(world);
    state.named = Some((start, old, new));
    state.sectors = sectors;
    let tag = match report {
        Report::Honest => HONEST,
        Report::Lying => LYING,
    };
    mark(world, tag)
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
    let warm = warm_state(world);
    let staged = warm.pass.as_ref().and_then(|pass| pass.staged.as_ref());
    let start = staged.and_then(|stage| warm.layout.prefix_unit(stage.slot(), 0));
    let start = start.map(|unit| unit * IO_UNIT as u64);
    let control = world.scene.control.clone();
    if let Some(start) = start
        && let Some(token) = waiting_write(&control, start)
    {
        let cut = cut_waiting(&control, (token, start), world.profile.root);
        abandon_pass(world);
        return record_cut(world, start, cut);
    }
    match advance(world, now) {
        Advanced::Waiting => waited(world),
        _ => premised(world, false, NAMED),
    }
}

fn cut_block(world: &mut Mixed<'_, '_, '_>, now: u64) -> u64 {
    let control = world.scene.control.clone();
    let Some((token, start)) = waiting_metadata(&control) else {
        world.owner_due = now;
        return waited(world);
    };
    let cut = cut_waiting(&control, (token, start), world.profile.root);
    record_cut(world, start, cut)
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
    use crate::storage::owner_fixture::{arena, storage_warm_as};
    let (shape, chunk_len) = super::super::Geometry::SealedWarm.shape();
    let storage = storage_warm_as(shape, chunk_len);
    let buffers = arena(8);
    let authority = crate::storage::ServingAuthority::fixture_under(session);
    let attached =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, media, authority);
    let (mut volume, control) = attached.ok()?;
    let roots = [0, IO_UNIT as u64];
    let inline = crate::storage::INLINE_RECOVERY.with(|cell| cell.replace(true));
    let mut out = Vec::with_capacity(16);
    let mut found = None;
    for _ in 0..1024 {
        found = (roots.iter()).find_map(|&at| waiting_write(&control, at).map(|token| (token, at)));
        if found.is_some() || volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        volume.release_parked();
        out.clear();
    }
    crate::storage::INLINE_RECOVERY.with(|cell| cell.set(inline));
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
    if record_cut(world, start, Some(cut)) == 0 || !world.history.marks.contains(&IMAGE_TORN) {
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
    let control = world.scene.control.clone();
    let acked = acknowledged(&control);
    let cut = control.cut(world.profile.root);
    let lying = cut.report == Report::Lying;
    let changed = (cut.sectors.iter())
        .any(|&sector| (acked.iter()).any(|&(start, end)| start <= sector && sector < end));
    cuts(world).sectors = cut.sectors;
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
    let keys: Vec<u8> = warm.published.iter().map(|row| row.0).collect();
    let resident = |storage: &Storage<TestPlatform>| {
        let held = |&&n: &&u8| resident_unit(storage, n).is_some();
        keys.iter().filter(held).copied().collect::<Vec<_>>()
    };
    let probed = world.probe_warm((&record, layout, session), resident);
    let resident = match probed {
        Some(Ok(resident)) => resident,
        Some(Err(_)) => {
            mark(world, PROBE_REFUSED);
            Vec::new()
        }
        None => return premised(world, false, PROBED),
    };
    warm_state(world).probed = Some(resident);
    mark(world, PROBED)
}

fn attach_reported(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    use crate::storage::device::identify_fixture::{HDD_CD02, facts_sized};
    use crate::storage::owner_fixture::{arena, storage_warm_as};
    use crate::storage::portable::scripted::ScriptedClock;
    use crate::storage::volume_fixture::{DEPTH, TICK, config_for};
    let config = crate::storage::device::sim::SimConfig {
        max_transfer: HDD_CD02.limits.command,
        ..config_for(7)
    };
    let facts = facts_sized(HDD_CD02, config.capacity / 512);
    let media = crate::storage::device::sim::media(config.capacity);
    let (disk, control) = crate::storage::device::sim::sim_attached(config, media, facts);
    let (shape, chunk_len) = super::super::Geometry::SealedWarm.shape();
    let storage = storage_warm_as(shape, chunk_len);
    let buffers = arena(8);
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
    drop(attached);
    let sent = control.accepted(Operation::Read) + control.accepted(Operation::Write);
    if premised(world, refused, REFUSED) == 0 {
        return 0;
    }
    premised(world, sent == 0, NO_COMMAND)
}

/// Key 3's publication outcome remains unknown until its suffix block lands. On a probed reopen, the probe supplies restore evidence for resident keys other than key 1. Unprobed reopens record lookup outcomes.
fn judge_cut(world: &mut Mixed<'_, '_, '_>, _: u64) -> u64 {
    let storage = world.storage();
    let landed = world.history.marks.contains(&SUFFIX_LANDED);
    let warm = world.history.warm.as_ref().expect("the warm-load state");
    let probed = warm.probed.as_ref();
    let served = |n: u8| probed.is_none() && warm.served.contains(&n);
    let restored = |n: u8| match probed {
        Some(resident) => resident.contains(&n),
        None => served(n) && resident_unit(storage, n).is_some(),
    };
    let tenure = Tenure {
        g: warm.successor >> 32,
        a: warm.successor & 0xFFFF_FFFF,
    };
    let unserved = probed.is_none() && !served(1);
    let served_3 = served(3);
    let mut judged = (0, None);
    for &(n, label, unit) in &warm.published {
        let mut rows = Script::new();
        rows.publish_sized(KeyId(n), label, 0, BODY);
        if n == 1 {
            rows.invalidate(KeyId(n), Answer::Acknowledged);
        }
        let captured = n == 2 || (n == 3 && (landed || restored(n)));
        if captured {
            rows.captured(REOPEN, (KeyId(n), label), CUT, (0, unit as u32));
        }
        rows.activate(REOPEN, Some(tenure), Some(CUT));
        rows.in_tenure(Some(tenure));
        if n != 1 && restored(n) {
            rows.restore(KeyId(n), label, CUT);
        }
        if probed.is_none() && served(n) {
            let op = rows.lookup(KeyId(n), Answer::Hit, Some(label));
            let bytes = Recorder::content(KeyId(n), label, 0, BODY);
            rows.deliver_sized(op, KeyId(n), label, (0, BODY), Answer::Complete, bytes);
        } else if probed.is_none() {
            rows.lookup(KeyId(n), Answer::Missing, None);
        }
        let verdict = check(&rows.finish());
        match verdict {
            Verdict::Violation(_) => {
                judged.1 = verdict.violated();
                break;
            }
            Verdict::Inconclusive(_) => {
                judged.1 = None;
                judged.0 = usize::MAX;
                break;
            }
            Verdict::Pass(_) if verdict.satisfies(&[Obligation::Restart]) => judged.0 += 1,
            Verdict::Pass(_) => {}
        }
    }
    let torn = world.history.marks.contains(&IMAGE_TORN);
    if unserved {
        mark(world, KEY_1_UNSERVED);
    }
    if torn && world.history.marks.contains(&KEY_3) && premised(world, !served_3, TAIL) == 0 {
        return 0;
    }
    let verdict = match judged {
        (_, Some(violated)) => Some(Some(violated)),
        (kept, None) if kept > 0 && kept != usize::MAX => None,
        _ => Some(None),
    };
    judged_restart(world, verdict)
}

const RECORD: [Step; 7] = [
    step("arm", always, arm_sealed),
    step("fence-pages", always, fence_pages),
    step("invalidate-1", always, invalidate_1),
    step("fill-2", always, fill_2),
    step("publish-2", fill_written, publish_2),
    step("start-pass", always, start_pass),
    step("publish-pass", pass_ready, publish_pass),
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
    RECORD,
    joined::<5, 4, 9>(
        [
            step("open-suffix", always, open_tenure_suffix),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3_halted),
            step("cut-block", always, cut_block),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC1_NO_CUT: [Step; 16] = joined(
    RECORD,
    joined::<5, 4, 9>(
        [
            step("open-suffix", always, open_tenure_suffix),
            step("fill-3", always, fill_3),
            step("publish-3", fill_written, publish_3),
            step("suffix-landed", suffix_landed, mark_landed),
            step("close-owner", always, close_first),
        ],
        REOPENED,
    ),
);

const PC2_HIDDEN: [Step; 17] = joined(
    [
        step("arm", always, arm_sealed),
        step("hide-cache", idle, hide_cache),
        step("fence-pages", always, fence_pages),
        step("invalidate-1", always, invalidate_1),
        step("fill-2", always, fill_2),
        step("publish-2", fill_written, publish_2),
        step("start-pass", always, start_pass),
        step("publish-pass", pass_ready, publish_pass),
    ],
    [
        step("open-suffix", always, open_tenure_suffix),
        step("fill-3", always, fill_3),
        step("publish-3", fill_written, publish_3),
        step("suffix-landed", suffix_landed, mark_landed),
        step("close-owner", always, close_first),
        step("cut-hidden", relaunchable, cut_hidden),
        step("probe", relaunchable, probe_hidden),
        step("judge-cut", always, judge_cut),
        JUDGE,
    ],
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
    HONEST,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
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
    NAMED,
    HONEST,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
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
    HONEST,
    OWNER_CLOSED,
    RELAUNCHED,
    LOADED_OPEN,
    LOOKED_UP,
    KEY_1_UNSERVED,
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
    PROBED,
    KEPT,
];

const PC2_PREMISE: &[&str] = &[HIDDEN, LYING, ACKED_CHANGED, PROBED];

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
    pub(super) point: Option<&'static str>,
    pub(super) end: Expect,
}

const LOST_ENTRY: Expect = Expect::Violation(Obligation::Restart, LOST);

pub(super) const PROFILE: [Row; 6] = [
    Row {
        name: "pc1-root",
        record: "no cache, sealed area; key 2 published, one checkpoint, key 1's INVALIDATE acknowledged",
        point: Some("cut-root"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-unit",
        record: "the same",
        point: Some("cut-unit"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-block",
        record: "the same, the suffix open",
        point: Some("cut-block"),
        end: Expect::Pass,
    },
    Row {
        name: "pc1-no-cut",
        record: "the same, the suffix open",
        point: None,
        end: Expect::Pass,
    },
    Row {
        name: "pc2-cache-hidden",
        record: "a hiding device, sealed area; the same, the second fill acknowledged",
        point: Some("cut-hidden"),
        end: LOST_ENTRY,
    },
    Row {
        name: "pc3-cache-reported",
        record: "the fixture facts of 1d0f:cd02",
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
    sealed(
        "pc3-cache-reported",
        &PC3_REPORTED,
        PC3_WITNESSES,
        Expect::Pass,
    ),
];

fn differs(history: &History, row: &Row) -> Option<String> {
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

    use super::super::super::Geometry;
    use super::super::tests::{ends_as_declared_at, first_failure};
    use super::super::{Expect, Failure, History, every};
    use super::{IMAGE, IMAGE_TORN, LOST, MIXED, PC1_NO_CUT, POWER_CUTS, PROFILE, differs};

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

    fn named(name: &str) -> &'static History {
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
        let altered = [
            (passing, &PROFILE[4]),
            (uncut, &PROFILE[0]),
            (unsealed, &PROFILE[1]),
            (History { ..POWER_CUTS[2] }, &PROFILE[3]),
        ];
        for (history, row) in &altered {
            assert!(
                differs(history, row).is_some(),
                "{} against {}",
                history.name,
                row.name
            );
        }
    }

    #[test]
    fn every_cut_history_ends_as_declared_under_its_pinned_roots() {
        for name in ["pc1-root", "pc1-unit", "pc1-block"] {
            for root in ROOTS {
                ends_as_declared_at(named(name), root);
                assert_eq!(IMAGE.get(), Some(IMAGE_TORN), "{name} at {root}");
            }
        }
    }

    #[test]
    fn the_hiding_control_fails_through_the_lost_entry_rule_under_its_pinned_roots() {
        let control = named("pc2-cache-hidden");
        assert!(!control.premise.is_empty());
        for root in CONTROL_ROOTS {
            assert_eq!(
                first_failure(control.name, root),
                Some(Failure::Violation(Obligation::Restart, LOST)),
                "at {root}"
            );
            ends_as_declared_at(control, root);
        }
    }

    #[test]
    #[should_panic(expected = "a retained entry outside every damage set was lost on host loss")]
    fn the_hiding_control_fails_through_the_lost_entry_rule() {
        let control = named("pc2-cache-hidden");
        let rules: Vec<_> = (CONTROL_ROOTS.iter())
            .map(|&root| match first_failure(control.name, root) {
                Some(Failure::Violation(Obligation::Restart, rule)) => rule,
                other => panic!("pc2-cache-hidden at {root} ended {other:?}"),
            })
            .collect();
        assert!(rules.iter().all(|rule| *rule == rules[0]), "{rules:?}");
        panic!("{}", rules[0]);
    }

    #[test]
    fn the_sibling_and_the_reported_cache_end_as_declared() {
        for name in ["pc1-no-cut", "pc3-cache-reported"] {
            for root in CONTROL_ROOTS {
                ends_as_declared_at(named(name), root);
            }
        }
    }

    #[test]
    fn a_pinned_root_tears_a_sealed_root_into_whole_old_and_whole_new_sectors() {
        ends_as_declared_at(named("pc1-root"), 66);
        assert!(
            MIXED.get(),
            "root 66 leaves whole old and whole new sectors"
        );
        assert_eq!(IMAGE.get(), Some(IMAGE_TORN));
    }
}
