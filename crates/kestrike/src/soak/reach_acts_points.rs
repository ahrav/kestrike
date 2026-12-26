use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::Path;

use super::*;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::Fault;

const ROOT_AREA: usize = 32_768;
const STEPS: usize = 300;

type Copy = Vec<(std::ffi::OsString, Vec<u8>)>;

fn stale() -> Option<SoakFailure> {
    Some(SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    })
}

fn act_of(failure: Option<SoakFailure>) -> &'static str {
    let Some(failure) = failure else {
        return "none";
    };
    let act = failure.remedy(Reach::Instance);
    match act {
        act if act.starts_with("this run proves nothing") => "RERUN",
        act if act.starts_with("keep the receipt") => "KEEP",
        act if act.starts_with("this run is no verdict") => "RECEIPT",
        act if act.starts_with("the volume's root slots record another") => "ZERO",
        act if act.starts_with("the volume's root slots are blank") => "BLANK",
        act if act.starts_with("a valid root slot of the volume holds") => "STALE",
        _ => "UNCLASSED",
    }
}

fn label_told(label: Option<Label>) -> String {
    match label {
        None => "unlabeled".to_owned(),
        Some(label) => format!(
            "{:?}:{:02x}{:02x}",
            label.state, label.id.0[0], label.id.0[1]
        ),
    }
}

fn format_told(format: Option<FormatId>) -> String {
    match format {
        None => "-".to_owned(),
        Some(id) => format!("{:02x}{:02x}", id.0[0], id.0[1]),
    }
}

fn told(run: &Result<Run, String>) -> String {
    match run {
        Err(error) => format!("ERR {error}"),
        Ok(run) => format!(
            "{} act={} E=({},{}) writes={} label={} format={} served={}",
            run.failure
                .map_or("pass".to_owned(), |failure| format!("{failure:?}")),
            act_of(run.failure),
            run.attempts.0,
            run.attempts.1,
            run.writes,
            label_told(run.label),
            format_told(run.format),
            run.witnesses.served
        ),
    }
}

fn go(lock: &mut OwnerLock, device: &Media) -> Result<Run, String> {
    run_over(lock, device, WIDE, soak_for(STEPS))
}

fn failure_of(run: &Result<Run, String>) -> Option<SoakFailure> {
    run.as_ref().ok().and_then(|run| run.failure)
}

fn passed(run: &Result<Run, String>) -> bool {
    matches!(run, Ok(run) if run.failure.is_none() && run.witnesses.served)
}

fn copied(state: &Path) -> Copy {
    store_bytes(state)
}

fn put_back(state: &Path, copy: &Copy) {
    let dir = state.join(super::super::STORE_DIR);
    if dir.exists() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    for (name, bytes) in copy {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(name))
            .unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
    }
}

fn zero(device: &Media, range: std::ops::Range<usize>) {
    device.borrow_mut()[range].fill(0);
}

fn put(device: &Media, image: &[u8]) {
    device.borrow_mut().copy_from_slice(image);
}

fn strict() -> bool {
    std::env::var_os("OAR10_STRICT").is_some()
}

struct Ground {
    state: std::path::PathBuf,
    lock: OwnerLock,
    device: Media,
    copies: Vec<Copy>,
    images: Vec<Vec<u8>>,
}

fn ground(name: &str, passes: usize) -> Ground {
    let (state, mut lock) = scratch(&format!("oar10-{name}"));
    let device = media(MEDIA);
    let (mut copies, mut images) = (Vec::new(), Vec::new());
    for pass in 0..passes {
        let run = go(&mut lock, &device);
        assert!(
            passed(&run),
            "premise: ground run {pass} passes: {}",
            told(&run)
        );
        copies.push(copied(&state));
        images.push(device.borrow().clone());
    }
    Ground {
        state,
        lock,
        device,
        copies,
        images,
    }
}

impl Ground {
    fn end(self) {
        let Self { state, lock, .. } = self;
        drop(lock);
        remove(&state);
    }
}

fn repeated(ground: &mut Ground, most: usize) -> (usize, Result<Run, String>) {
    let mut refused = 0;
    loop {
        let run = go(&mut ground.lock, &ground.device);
        if failure_of(&run) != stale() || refused >= most {
            return (refused, run);
        }
        refused += 1;
    }
}

#[test]
fn a_stale_session_and_each_step_of_its_line() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut breaks = Vec::new();
    for behind in 1..=3_usize {
        let mut made = ground(&format!("stale-{behind}"), 4);
        put_back(&made.state, &made.copies[3 - behind]);
        let refused = go(&mut made.lock, &made.device);
        println!(
            "OAR10 A stale behind={behind} | the store put back from the copy {behind} behind: {}",
            told(&refused)
        );
        if failure_of(&refused) != stale() {
            breaks.push(format!(
                "behind={behind}: no StaleSession: {}",
                told(&refused)
            ));
        }
        let spent = copied(&made.state);
        put_back(&made.state, &made.copies[3]);
        let restored = go(&mut made.lock, &made.device);
        println!(
            "OAR10 A stale behind={behind} | act 1, the last copy put back: {}",
            told(&restored)
        );
        if !passed(&restored) {
            breaks.push(format!(
                "behind={behind}: the store that last attached does not pass: {}",
                told(&restored)
            ));
        }
        made.end();

        let mut made = ground(&format!("stale-repeat-{behind}"), 4);
        put_back(&made.state, &made.copies[3 - behind]);
        let (refusals, run) = repeated(&mut made, 12);
        println!(
            "OAR10 B stale behind={behind} | repeated under the stale store: {refusals} refusals, then {}",
            told(&run)
        );
        let second = go(&mut made.lock, &made.device);
        println!(
            "OAR10 B stale behind={behind} | the run behind that pass: {}",
            told(&second)
        );
        let other = copied(&made.state);
        put_back(&made.state, &made.copies[3]);
        let (first_refusals, first) = repeated(&mut made, 12);
        println!(
            "OAR10 B stale behind={behind} | then the first store put back: {first_refusals} refusals, then {}",
            told(&first)
        );
        drop((spent, other));
        made.end();
    }
    let (state, mut lock) = scratch("oar10-stale-new");
    let fresh = go(&mut lock, &media(MEDIA));
    println!(
        "OAR10 A stale | act 2, another medium under a new state directory: {}",
        told(&fresh)
    );
    if !passed(&fresh) {
        breaks.push(format!(
            "a new medium under a new state directory: {}",
            told(&fresh)
        ));
    }
    drop(lock);
    remove(&state);
    println!("OAR10 A stale breaks: {}", breaks.len());
    for line in &breaks {
        println!("OAR10 BREAK stale | {line}");
    }
    assert!(!strict() || breaks.is_empty(), "{breaks:?}");
}

fn blank() -> Option<SoakFailure> {
    Some(SoakFailure::Metadata {
        outcome: MetadataOutcome::BlankDevice,
    })
}

fn payload_units(device: &Media) -> usize {
    let bytes = device.borrow();
    bytes[ROOT_AREA..]
        .chunks(IO_UNIT)
        .filter(|unit| unit.iter().any(|&byte| byte != 0))
        .count()
}

fn line_of(lock: &OwnerLock) -> String {
    let record = shard_now(lock);
    format!("g={:?} E={}", record.generation, record.attempts)
}

#[test]
fn a_blank_device_under_a_committed_label_and_each_step_of_its_line() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut breaks = Vec::new();

    let mut made = ground("blank-area", 2);
    zero(&made.device, 0..ROOT_AREA);
    let refused = go(&mut made.lock, &made.device);
    println!(
        "OAR10 A blank | the root area zeroed behind a committed label: {}",
        told(&refused)
    );
    if failure_of(&refused) != blank() {
        breaks.push(format!(
            "a zeroing behind the label does not end BlankDevice: {}",
            told(&refused)
        ));
    }
    let again = go(&mut made.lock, &made.device);
    println!("OAR10 B blank | the plain rerun: {}", told(&again));
    put(&made.device, &made.images[1]);
    let restored = go(&mut made.lock, &made.device);
    println!(
        "OAR10 A blank | act 1, the volume put back as its last run left it: {}",
        told(&restored)
    );
    if !passed(&restored) {
        breaks.push(format!(
            "the restored volume does not pass: {}",
            told(&restored)
        ));
    }
    made.end();

    let mut made = ground("blank-slots", 2);
    zero(&made.device, 0..2 * IO_UNIT);
    let slots = go(&mut made.lock, &made.device);
    println!(
        "OAR10 B blank | the two nominal slots alone zeroed: {}",
        told(&slots)
    );
    let other = media(MEDIA);
    let under_old = go(&mut made.lock, &other);
    println!(
        "OAR10 B blank | another blank medium under the old state directory: {}",
        told(&under_old)
    );
    if failure_of(&under_old) != blank() {
        breaks.push(format!(
            "a replacement under the old state directory: {}",
            told(&under_old)
        ));
    }
    made.end();

    let made = ground("blank-new", 2);
    let old_line = line_of(&made.lock);
    zero(&made.device, 0..ROOT_AREA);
    let left = payload_units(&made.device);
    let (state, mut lock) = scratch("oar10-blank-new-state");
    let reissued = go(&mut lock, &made.device);
    println!(
        "OAR10 B blank | the zeroed medium ({left} payload units left) under a new state directory: {} | old store {old_line}, new store {}",
        told(&reissued),
        line_of(&lock)
    );
    let replaced = go(&mut lock, &media(MEDIA));
    println!(
        "OAR10 B blank | a blank medium under that new state directory behind it: {}",
        told(&replaced)
    );
    drop(lock);
    remove(&state);
    made.end();

    let (state, mut lock) = scratch("oar10-blank-act-2");
    let fresh = go(&mut lock, &media(MEDIA));
    println!(
        "OAR10 A blank | act 2, a replacement under a new state directory: {}",
        told(&fresh)
    );
    if !passed(&fresh) {
        breaks.push(format!(
            "a replacement under a new state directory: {}",
            told(&fresh)
        ));
    }
    drop(lock);
    remove(&state);
    println!("OAR10 A blank breaks: {}", breaks.len());
    for line in &breaks {
        println!("OAR10 BREAK blank | {line}");
    }
    assert!(!strict() || breaks.is_empty(), "{breaks:?}");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lab {
    Unlabeled,
    Pending,
    Committed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Roots {
    Blank,
    Own,
    OwnAlone,
    OwnBehind,
    Other,
    OwnOther,
    OtherOwn,
    Others,
    Stale,
    Sealed,
}

const ROOTS: [Roots; 10] = [
    Roots::Blank,
    Roots::Own,
    Roots::OwnAlone,
    Roots::OwnBehind,
    Roots::Other,
    Roots::OwnOther,
    Roots::OtherOwn,
    Roots::Others,
    Roots::Stale,
    Roots::Sealed,
];

fn unit(at: usize) -> std::ops::Range<usize> {
    at * IO_UNIT..(at + 1) * IO_UNIT
}

fn image_of(name: &str, sealed: bool) -> Vec<u8> {
    use crate::storage::device::BlockWrite;
    let held = sealed.then(|| crate::storage::volume_fixture::OneBlock::hold(BlockWrite::Sealed));
    let made = ground(name, 1);
    let image = made.device.borrow().clone();
    made.end();
    drop(held);
    image
}

fn pending_ground(name: &str) -> Ground {
    use std::os::unix::fs::PermissionsExt as _;
    let (state, mut lock) = scratch(&format!("oar10-{name}"));
    let device = media(MEDIA);
    let run = run_over(&mut lock, &device, WIDE, |scene, lock| {
        let mut armed = false;
        for _ in 0..STEPS {
            scene.step();
            if !armed && shard_now(lock).label.is_some() {
                refuse_the_next_label_write(lock);
                armed = true;
            }
            if scene.soak.failure().is_some() {
                break;
            }
        }
        crate::soak::open::AT_LABEL_WRITE.with_borrow_mut(|hook| *hook = None);
    });
    let shard = state.join(super::super::STORE_DIR).join("shard-1");
    std::fs::set_permissions(shard, std::fs::Permissions::from_mode(0o600)).unwrap();
    let label = shard_now(&lock).label.map(|label| label.state);
    assert_eq!(label, Some(LabelState::Pending), "premise: {}", told(&run));
    let (copies, images) = (vec![copied(&state)], vec![device.borrow().clone()]);
    Ground {
        state,
        lock,
        device,
        copies,
        images,
    }
}

fn planted(made: &mut Ground, roots: Roots, others: &[Vec<u8>; 3]) -> bool {
    let [y, w, sealed] = others;
    let mut bytes = made.device.borrow_mut();
    match roots {
        Roots::Blank => bytes[..ROOT_AREA].fill(0),
        Roots::Own => {}
        Roots::OwnAlone => bytes[unit(1)].fill(0),
        Roots::OwnBehind => bytes[unit(0)].fill(0),
        Roots::Other => bytes[..ROOT_AREA].copy_from_slice(&y[..ROOT_AREA]),
        Roots::OwnOther => bytes[unit(1)].copy_from_slice(&y[unit(1)]),
        Roots::OtherOwn => bytes[unit(0)].copy_from_slice(&y[unit(0)]),
        Roots::Others => {
            bytes[unit(0)].copy_from_slice(&y[unit(0)]);
            bytes[unit(1)].copy_from_slice(&w[unit(1)]);
        }
        Roots::Stale => {
            drop(bytes);
            if made.copies.len() < 2 {
                return false;
            }
            put_back(&made.state, &made.copies[0]);
        }
        Roots::Sealed => bytes[..ROOT_AREA].copy_from_slice(&sealed[..ROOT_AREA]),
    }
    true
}

fn own_roots(roots: Roots) -> bool {
    matches!(
        roots,
        Roots::Own
            | Roots::OwnAlone
            | Roots::OwnBehind
            | Roots::OwnOther
            | Roots::OtherOwn
            | Roots::Stale
    )
}

fn foreign_roots(roots: Roots) -> bool {
    matches!(
        roots,
        Roots::Other | Roots::OwnOther | Roots::OtherOwn | Roots::Others | Roots::Sealed
    )
}

#[test]
fn each_label_state_over_each_root_pair_and_the_zeroing_where_its_line_offers_it() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let others = [
        image_of("other-y", false),
        image_of("other-w", false),
        image_of("other-sealed", true),
    ];
    let (mut pairs, mut offered, mut breaks) = (0, Vec::new(), Vec::new());
    for lab in [Lab::Unlabeled, Lab::Pending, Lab::Committed] {
        for roots in ROOTS {
            if lab == Lab::Unlabeled && own_roots(roots) {
                continue;
            }
            let name = format!("c-{lab:?}-{roots:?}").to_lowercase();
            let mut made = match lab {
                Lab::Unlabeled => ground(&name, 0),
                Lab::Pending => pending_ground(&name),
                Lab::Committed => ground(&name, 2),
            };
            if !planted(&mut made, roots, &others) {
                made.end();
                continue;
            }
            pairs += 1;
            let before = made.device.borrow().clone();
            let run = go(&mut made.lock, &made.device);
            let kept = *made.device.borrow() == before;
            println!(
                "OAR10 C | label={lab:?} roots={roots:?} | {} kept={kept}",
                told(&run)
            );
            if foreign_roots(roots) && !kept {
                breaks.push(format!(
                    "label={lab:?} roots={roots:?}: a run wrote over another store's root: {}",
                    told(&run)
                ));
            }
            if act_of(failure_of(&run)) == "ZERO" {
                offered.push(format!("label={lab:?} roots={roots:?}"));
                zero(&made.device, 0..ROOT_AREA);
                let next = go(&mut made.lock, &made.device);
                println!(
                    "OAR10 C | label={lab:?} roots={roots:?} | then the root area zeroed: {}",
                    told(&next)
                );
                if act_of(failure_of(&next)) == "ZERO" {
                    breaks.push(format!("label={lab:?} roots={roots:?}: the zeroing ends in the refusal it answers: {}", told(&next)));
                }
                if lab == Lab::Committed && failure_of(&next) != blank() {
                    breaks.push(format!("label={lab:?} roots={roots:?}: behind a committed label the zeroed volume does not end BlankDevice: {}", told(&next)));
                }
                if lab != Lab::Committed && !passed(&next) {
                    breaks.push(format!(
                        "label={lab:?} roots={roots:?}: the next run does not format and pass: {}",
                        told(&next)
                    ));
                }
            }
            made.end();
        }
    }
    println!(
        "OAR10 C pairs: {pairs}; the zeroing offered in {}: {offered:?}",
        offered.len()
    );
    println!("OAR10 C breaks: {}", breaks.len());
    for line in &breaks {
        println!("OAR10 BREAK states | {line}");
    }
    assert!(!strict() || breaks.is_empty(), "{breaks:?}");
}

const KINDS: [char; 4] = ['F', 'S', 'C', 'M'];

fn fault(kind: char, at: usize) -> Fault {
    let source = if at == 0 { IO_UNIT as u64 } else { 0 };
    match kind {
        'F' => Fault::Status(crate::storage::DeviceStatus::Kernel(-5)),
        'S' => Fault::Short { units: 0 },
        'C' => Fault::CorruptSuccess,
        _ => Fault::MisdirectedRead { source },
    }
}

struct Misread {
    run: Result<Run, String>,
    applied: usize,
    missed: usize,
    reads: usize,
}

fn misread(lock: &mut OwnerLock, device: &Media, plan: &[(usize, char)]) -> Misread {
    let counts = Cell::new((0, 0, 0));
    let run = run_over(lock, device, WIDE, |scene, _| {
        let control = scene.soak.device.clone().unwrap();
        let (mut seen, mut applied, mut missed) = (0, 0, 0);
        for _ in 0..STEPS {
            scene.step();
            if control.accepted(Operation::Write) == 0 {
                let tokens = read_tokens(&control);
                for (at, &token) in tokens.iter().enumerate().skip(seen) {
                    let Some(&(_, kind)) = plan.iter().find(|(number, _)| *number == at) else {
                        continue;
                    };
                    match control.try_fault(token, fault(kind, at)) {
                        Ok(()) => applied += 1,
                        Err(_) => missed += 1,
                    }
                }
                seen = tokens.len();
                counts.set((applied, missed, seen));
            }
            if scene.soak.failure().is_some() {
                break;
            }
        }
    });
    let (applied, missed, reads) = counts.get();
    Misread {
        run,
        applied,
        missed,
        reads,
    }
}

fn plans(reads: usize) -> Vec<Vec<(usize, char)>> {
    let mut plans = Vec::new();
    for first in 0..reads {
        for kind in KINDS {
            plans.push(vec![(first, kind)]);
            for second in first + 1..reads {
                for other in KINDS {
                    plans.push(vec![(first, kind), (second, other)]);
                }
            }
        }
    }
    plans
}

fn plan_told(plan: &[(usize, char)]) -> String {
    let parts: Vec<String> = plan
        .iter()
        .map(|(at, kind)| format!("{at}{kind}"))
        .collect();
    parts.join("+")
}

#[test]
fn wrong_reads_of_one_run_over_a_sound_volume_and_the_plain_rerun() {
    use std::collections::BTreeMap;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut made = ground("misread", 2);
    let clean = misread(&mut made.lock, &made.device, &[]);
    assert!(passed(&clean.run), "premise: {}", told(&clean.run));
    let reads = clean.reads;
    println!(
        "OAR10 D ground | {reads} reads ahead of the first write: {}",
        told(&clean.run)
    );
    let mut own = shard_now(&made.lock).label;
    let mut tally: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let (mut judged, mut unjudged, mut grounds) = (0, 0, 1);
    let (mut steps, mut breaks) = (Vec::new(), Vec::new());
    for plan in plans(reads) {
        let before = made.device.borrow().clone();
        let planted = misread(&mut made.lock, &made.device, &plan);
        let wrote = *made.device.borrow() != before;
        let rerun = go(&mut made.lock, &made.device);
        let label = shard_now(&made.lock).label;
        let failure = failure_of(&planted.run);
        let act = act_of(failure);
        let ended = match &planted.run {
            Err(error) => format!("ERR {error}"),
            Ok(_) => failure.map_or("pass".to_owned(), |failure| format!("{failure:?}")),
        };
        let behind = match passed(&rerun) {
            true => "pass".to_owned(),
            false => told(&rerun),
        };
        let class = format!("{ended} act={act} wrote={wrote} | rerun {behind}");
        if planted.applied == plan.len() && planted.missed == 0 {
            judged += 1;
            let entry = tally
                .entry(format!("size={} | {class}", plan.len()))
                .or_insert_with(|| (0, plan_told(&plan)));
            entry.0 += 1;
            if matches!(act, "ZERO" | "BLANK" | "STALE") {
                steps.push(format!("{} | {class}", plan_told(&plan)));
            }
            if failure.is_some() && wrote {
                breaks.push(format!(
                    "{}: a refused run wrote: {class}",
                    plan_told(&plan)
                ));
            }
        } else {
            unjudged += 1;
        }
        if label != own || !passed(&rerun) {
            if planted.applied == plan.len() {
                breaks.push(format!(
                    "{}: the volume is not sound behind the rerun: label {} then {} | {class}",
                    plan_told(&plan),
                    label_told(own),
                    label_told(label)
                ));
            }
            made.end();
            made = ground(&format!("misread-{grounds}"), 2);
            grounds += 1;
            own = shard_now(&made.lock).label;
        }
    }
    made.end();
    for (class, (count, first)) in &tally {
        println!("OAR10 D | {count} | {class} | first {first}");
    }
    println!("OAR10 D sets judged: {judged}; not applied: {unjudged}; grounds: {grounds}");
    println!(
        "OAR10 D sets that print a step over a sound volume: {}",
        steps.len()
    );
    for line in &steps {
        println!("OAR10 D step | {line}");
    }
    println!("OAR10 D breaks: {}", breaks.len());
    for line in &breaks {
        println!("OAR10 BREAK misread | {line}");
    }
    assert!(
        !strict() || (breaks.is_empty() && steps.is_empty()),
        "{breaks:?} {steps:?}"
    );
}

#[test]
fn wrong_reads_of_a_first_run_over_another_store_s_volume() {
    use std::collections::BTreeMap;
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let other = image_of("first-other", false);
    let mut tally: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let (mut judged, mut unjudged, mut breaks) = (0, 0, Vec::new());
    for plan in plans(8) {
        let mut made = ground("first", 0);
        put(&made.device, &other);
        let planted = misread(&mut made.lock, &made.device, &plan);
        let wrote = *made.device.borrow() != other;
        let failure = failure_of(&planted.run);
        let ended = match &planted.run {
            Err(error) => format!("ERR {error}"),
            Ok(_) => failure.map_or("pass".to_owned(), |failure| format!("{failure:?}")),
        };
        let class = format!("{ended} act={} wrote={wrote}", act_of(failure));
        if planted.applied == plan.len() && planted.missed == 0 {
            judged += 1;
            let entry = tally
                .entry(format!("size={} | {class}", plan.len()))
                .or_insert_with(|| (0, plan_told(&plan)));
            entry.0 += 1;
            if wrote {
                breaks.push(format!(
                    "{} | {class} | {}",
                    plan_told(&plan),
                    told(&planted.run)
                ));
            }
        } else {
            unjudged += 1;
        }
        made.end();
    }
    for (class, (count, first)) in &tally {
        println!("OAR10 D2 | {count} | {class} | first {first}");
    }
    println!("OAR10 D2 sets judged: {judged}; not applied: {unjudged}");
    println!("OAR10 D2 breaks: {}", breaks.len());
    for line in &breaks {
        println!("OAR10 BREAK first | {line}");
    }
    assert!(!strict() || breaks.is_empty(), "{breaks:?}");
}

#[test]
fn a_host_lost_inside_a_run_and_the_last_copy_of_its_store() {
    let _assumed = crate::storage::device::assume_supplies(DeviceKind::Nvme);
    let mut made = ground("lost", 3);
    let (mut cuts, mut refused, mut second_passes) = (0, 0, 0);
    let mut first = None;
    for at in (0..40).chain((40..STEPS).step_by(20)) {
        put(&made.device, &made.images[2]);
        put_back(&made.state, &made.copies[2]);
        let cut = std::cell::RefCell::new(None);
        let device = Rc::clone(&made.device);
        let lost = run_over(&mut made.lock, &made.device, WIDE, |scene, _| {
            let control = scene.soak.device.clone().unwrap();
            for turn in 0..STEPS {
                if turn == at {
                    let writes = control.accepted(Operation::Write);
                    *cut.borrow_mut() = Some((device.borrow().clone(), writes));
                }
                scene.step();
            }
        });
        assert!(
            passed(&lost),
            "premise: the run that is lost serves: {}",
            told(&lost)
        );
        let (image, writes) = cut.into_inner().expect("the cut's image");
        put(&made.device, &image);
        put_back(&made.state, &made.copies[2]);
        let next = go(&mut made.lock, &made.device);
        cuts += 1;
        let stale_now = failure_of(&next) == stale();
        if stale_now {
            refused += 1;
            first.get_or_insert((at, writes));
            let again = go(&mut made.lock, &made.device);
            second_passes += usize::from(passed(&again));
        }
        println!(
            "OAR10 L | the host lost at step {at} ({writes} writes accepted), the last copy put back: {}",
            told(&next)
        );
    }
    println!(
        "OAR10 L cuts: {cuts}; StaleSession under the last copy: {refused}, the first at {first:?}; the run behind it passes: {second_passes}"
    );
    made.end();
}
