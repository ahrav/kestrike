super::super::binding::head_form! {
use std::cell::{Cell as Count, RefCell};
use std::ffi::OsString;

use super::*;
use super::super::binding::{Binder, Host, INSTANCE, Unbound};
use super::super::commands::{Var, launched};
use super::super::inputs::{Base, Reader};
use super::super::record::{IDENTITY, identity};
use super::super::replace::{GENERATION, INTENT, intended, unfinished};
use super::super::replace_tests::act::{
    REACHES, Reached, cycle_of, handed_back, mapped, served, shard,
};
use crate::bind::authority_tests::Setup;

const NAME: &str = "KESTRIKE_CELL_VOLUME";
const NODE: &str = "nvme1n1";
const CUT: &str = "and any other step begins again at a wipe";

/// `Stood` pairs the owner's soak store with a test host that presents the successor's disk on its kernel
/// driver. `binds` counts bind calls.
struct Stood {
    setup: Setup,
    _scratch: Scratch,
    host: Host,
    spare: Option<crate::bind::OwnerLock>,
    binds: Count<u32>,
    volumes: RefCell<Vec<Option<String>>>,
    words: Vec<(String, String)>,
}

impl Stood {
    fn over(setup: Setup, serial: &str) -> Self {
        let scratch = state_scratch();
        let root = scratch.path();
        let inputs = root.join("inputs");
        let spare = root.join("spare");
        for dir in [&inputs, &spare] {
            std::fs::create_dir(dir).unwrap();
            std::fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
        }
        let workload = include_str!("../fixtures/workload.json");
        std::fs::write(inputs.join("workload.json"), workload).unwrap();
        let host = super::super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
        let bdf = Record::sample().standing(Check::Current).unwrap().0;
        planted(&host, "nvme1", bdf.bdf(), serial, EBS);
        on_driver(&host, bdf.bdf(), "nvme");
        let mut words = vars(&setup.state);
        let workload = inputs.join("workload.json").to_str().unwrap().to_owned();
        words.insert(Reader::name("WORKLOAD"), workload);
        words.insert(Reader::name("EVENT"), "replace".to_owned());
        let bytes = super::super::owner_tests::shape().bytes;
        words.insert(Reader::name("BYTES"), bytes.to_string());
        Self {
            spare: Some(crate::bind::OwnerLock::acquire(&spare).unwrap()),
            setup,
            _scratch: scratch,
            host,
            binds: Count::new(0),
            volumes: RefCell::new(Vec::new()),
            words: words.into_iter().collect(),
        }
    }

    fn dir(&self) -> &Path {
        &self.setup.state
    }

    fn records(&self, kind: &str) -> Vec<String> {
        let prefix = format!("cell-{kind}.");
        let mut names: Vec<String> = (std::fs::read_dir(self.dir()).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(&prefix))
            .collect();
        names.sort();
        names
    }

    fn listed(&self) -> Vec<(String, Vec<u8>)> {
        let mut entries = super::super::replace_tests::listed(self.dir());
        entries.retain(|(name, _)| name != LIFECYCLE);
        entries
    }

    fn tenure(&self) -> (u64, u32, String) {
        let held = shard(&self.setup);
        (held.generation.get(), held.attempts, held.active.as_str().to_owned())
    }
}

/// `start` calls `launched` with the owner lock free and a bind that refuses and leaves the disk on its kernel
/// driver. When `kinded` is true, the binder reports the cache name from `var`.
fn start(stood: &RefCell<Stood>, var: Var<'_>, kinded: bool) -> i32 {
    let mut stood = stood.borrow_mut();
    let spare = stood.spare.take().expect("the spare lock");
    drop(std::mem::replace(&mut stood.setup.lock, spare));
    let exercise = Exercise::read(var).unwrap();
    let manifest = Bound::on("nvme").mappings.manifest();
    let volume = var(NAME).and_then(|volume| volume.into_string().ok());
    stood.volumes.borrow_mut().push(volume.clone());
    let state = stood.dir().to_owned();
    let exit = {
        let refused = || {
            stood.binds.set(stood.binds.get() + 1);
            Err(Unbound {
                why: "refused".to_owned(),
                unrestored: false,
                manifest: false,
            })
        };
        let seams = Seams {
            bind: Some(&refused),
            stated: volume.as_deref().filter(|_| kinded),
            case: kinded.then_some(super::super::binding::PARKS),
            ..Seams::default()
        };
        let binder = Binder::new(stood.host.clone(), exercise.base.state.clone());
        let binder = Told(binder, Ok(None), Steps::default(), seams);
        let mut units = Spanned {
            state: &state,
            opens: false,
            held: Vec::new(),
            ran: Vec::new(),
            stopped: Vec::new(),
        };
        let digest = loaded_digest();
        let inputs = (&exercise, &manifest, digest.as_str());
        let held = state_held(&exercise.base.state, euid()).unwrap();
        let clocks = ((Some(1), None, None), true);
        let caller = (euid(), &stood.host);
        let exit = exit_told(launched(var, &held, &binder, inputs, &mut units, clocks, caller));
        assert!(units.ran.is_empty(), "a refused bind runs no unit: {:?}", units.ran);
        exit
    };
    let again = crate::bind::OwnerLock::acquire(&state).unwrap();
    let spare = std::mem::replace(&mut stood.setup.lock, again);
    stood.spare = Some(spare);
    exit
}

fn former_served(reached: &Reached) -> (Setup, Base) {
    let mut setup = Setup::new();
    mapped(&mut setup, reached, reached.a);
    let a = served(&mut setup, reached.reach);
    let base = cycle_of(&setup, reached.a.0, &a);
    handed_back(&setup);
    (setup, base)
}

fn named(stood: &Stood, base: &Base) -> Option<String> {
    let line = state::read(stood.dir(), IDENTITY).unwrap()?;
    let serials = [REACHES[0].a.0, REACHES[0].b.0, REACHES[1].a.0, REACHES[1].b.0];
    let own = |serial: &&str| identity(base, serial, NODE) == line;
    serials.into_iter().find(own).map(str::to_owned)
}

#[test]
fn a_bind_refused_on_another_disk_leaves_the_intent_and_the_next_start_reaches_its_bind() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0].serials(REACHES[1].a.0, REACHES[1].b.0);
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let (setup, base) = former_served(reached);
    let mut stood = Stood::over(setup, reached.b.0);
    stood.words.push((NAME.to_owned(), reached.a.1.to_owned()));
    let former = stood.tenure();
    assert_eq!(former, (1, 1, reached.a.1.to_owned()));
    let stood = RefCell::new(stood);
    for (starts, binds) in [(2, 1), (3, 2)] {
        let words = stood.borrow().words.clone();
        let var = |name: &str| {
            let own = words.iter().find(|(word, _)| word == name);
            own.map(|(_, value)| OsString::from(value))
        };
        assert_eq!(start(&stood, &var, true), 1, "start {starts}: the bind's exit");
        let stood = stood.borrow();
        assert_eq!(stood.binds.get(), binds, "start {starts} reached its bind");
        let started: Vec<String> = (1..=starts).map(|start| format!("cell-start.{start}")).collect();
        assert_eq!(stood.records("start"), started);
        assert_eq!(stood.records(INTENT), ["cell-intent.2"], "start {starts}");
        assert_eq!(stood.records("open"), ["cell-open.1"], "start {starts}");
        assert_eq!(stood.records("tenure"), ["cell-tenure.1"], "start {starts}");
        assert!(stood.records(GENERATION).is_empty(), "start {starts}");
        assert_eq!(named(&stood, &base).as_deref(), Some(reached.b.0));
        assert_eq!(stood.tenure(), former, "start {starts}: the shard record");
        let cut = unfinished(&base).expect_err("the intent stands");
        assert!(cut.ends_with(CUT), "{cut}");
    }
    let read = stood.borrow();
    let under = Some(reached.a.1.to_owned());
    assert_eq!(*read.volumes.borrow(), [under.clone(), under], "each start ran under the cache's name");
    let intent = intended(read.dir(), 2, &base).unwrap().expect("the intent record");
    assert_eq!(intent.successor.as_str(), reached.b.0);
    drop(read);
    for (parks, name) in [(false, reached.a.1), (true, reached.b.1)] {
        let words = stood.borrow().words.clone();
        let var = |word: &str| {
            let own = words.iter().find(|(own, _)| own == word);
            own.map(|(own, value)| OsString::from(if own == NAME { name } else { value.as_str() }))
        };
        let standing = stood.borrow().listed();
        assert_eq!(start(&stood, &var, parks), 2, "parks {parks} under {name}");
        assert_eq!(stood.borrow().listed(), standing, "parks {parks} under {name}");
        assert_eq!(stood.borrow().binds.get(), 2, "parks {parks} under {name}");
    }
}

#[test]
fn a_replace_start_of_the_network_kind_is_refused_ahead_of_its_bind_with_nothing_written() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0].serials(REACHES[1].a.0, REACHES[1].b.0);
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let (setup, base) = former_served(reached);
    let stood = Stood::over(setup, reached.b.0);
    let former = stood.tenure();
    let standing = stood.listed();
    let stood = RefCell::new(stood);
    for _ in 0..2 {
        let words = stood.borrow().words.clone();
        let var = |name: &str| {
            let own = words.iter().find(|(word, _)| word == name);
            own.map(|(_, value)| OsString::from(value))
        };
        assert_eq!(start(&stood, &var, false), 2);
        let stood = stood.borrow();
        assert_eq!(stood.binds.get(), 0, "the start ends ahead of its bind");
        assert_eq!(stood.listed(), standing);
        assert_eq!(named(&stood, &base).as_deref(), Some(reached.a.0));
        assert_eq!(stood.tenure(), former);
    }
}

#[test]
fn a_gated_probe_of_an_owner_of_another_session_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic()
 {
    use std::os::unix::ffi::OsStringExt;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_PROBE";
    if let Some(root) = stalled_child_root(ROOT) {
        super::super::super::gated::boundary_tests::probed_an_owner_of_another_session(&root);
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::replaced::",
        "a_gated_probe_of_an_owner_of_another_session_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let state = || {
        let path = std::fs::read(root.join("state"))?;
        Ok::<_, std::io::Error>(std::path::PathBuf::from(OsString::from_vec(path)))
    };
    let (text, ended) = stalled(case, (ROOT, root), || lifecycle(&state()?));
    assert_eq!(text, "cell: the reply is of session 5\n");
    let exit = std::fs::read_to_string(root.join("ended"));
    assert_eq!(exit.as_deref().ok(), Some("1"), "the child's end: {ended}");
    assert!(ended.success(), "{ended}");
}

#[test]
fn a_gated_probe_frees_the_lifecycle_lock_ahead_of_the_stalled_line_of_a_leftover_it_cleared() {
    use std::os::unix::ffi::OsStringExt;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_LEFTOVER";
    if let Some(root) = stalled_child_root(ROOT) {
        super::super::super::gated::boundary_tests::probed_over_an_empty_leftover(&root);
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::replaced::",
        "a_gated_probe_frees_the_lifecycle_lock_ahead_of_the_stalled_line_of_a_leftover_it_cleared",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let state = || {
        let path = std::fs::read(root.join("state"))?;
        Ok::<_, std::io::Error>(std::path::PathBuf::from(OsString::from_vec(path)))
    };
    let (text, ended) = stalled(case, (ROOT, root), || lifecycle(&state()?));
    let opening = "removed the staging entry \"cell-boundary.1.tmp\" in ";
    let closing = format!(": a file of user {} with one name, empty\n", euid());
    let one_line = text.matches('\n').count() == 1;
    assert!(
        text.starts_with(opening) && text.ends_with(&closing) && one_line,
        "the probe's error stream: {text:?}"
    );
    let exit = std::fs::read_to_string(root.join("ended"));
    assert_eq!(exit.as_deref().ok(), Some("0"), "the child's end: {ended}");
    assert!(ended.success(), "{ended}");
}
}
