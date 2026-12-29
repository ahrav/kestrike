use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::acceptance::{Judged, Stepped, Unjudged, concluded_for, limits, reserved, step};
use super::super::bound::{Recorded, inspection_arena, recorded, release};
use super::super::output::Sink;
use super::{HeldRefusal, PAGE_BYTES, Start, Unadmitted, admitted};
use crate::bind::authority_tests::Setup;
use crate::bind::fixture::host_at;
use crate::bind::{ArenaReleased, BOOT_MARK_NAME, HELD_RECORD_NAME, NvmeBinding, OwnerLock};
use crate::exact_child::{self, ExactChild, Outcome};
use crate::native::{Environment, registration_tests};
use crate::storage::device::{Live, Scripted, recorded_attach};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, Named, Provenance};

const LIBRARY: &str = "library-0";

struct Rig {
    setup: Setup,
    pool: PathBuf,
    instance: String,
    boot: String,
    nvme: NvmeBinding,
}

type Listing = Vec<(String, Vec<(String, u64)>)>;

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

impl Rig {
    fn new(bdf: &str) -> Self {
        Self::over(recorded_attach(0, Live::Recorded, bdf))
    }

    fn over(setup: Setup) -> Self {
        let Recorded {
            instance,
            boot,
            nvme,
            ..
        } = recorded(setup.host(), &setup.lock).unwrap();
        let pool = setup.state.with_extension("pool");
        fs::create_dir(&pool).unwrap();
        Self {
            setup,
            pool,
            instance,
            boot,
            nvme,
        }
    }

    fn admitted(&self, pages: u64) -> Result<Start<'_>, Unadmitted> {
        let lock = &self.setup.lock;
        let files = lock.held_start(&self.pool).unwrap().paged(PAGE_BYTES);
        admitted(self.setup.host(), lock, &self.pool, Some(files), pages)
    }

    fn entry(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.setup.state.join(name)).ok()
    }

    fn stands(&self) -> (Option<String>, Option<String>) {
        (self.entry(BOOT_MARK_NAME), self.entry(HELD_RECORD_NAME))
    }

    fn held(&self) -> Listing {
        let owners = names(&self.pool);
        let [owner] = &owners[..] else {
            assert_eq!(owners, [""; 0], "one owner's directory at the most");
            return Vec::new();
        };
        let owner = self.pool.join(owner);
        let sized = |start: &String| {
            let dir = owner.join(start);
            let files = names(&dir).into_iter();
            let sized = files.map(|file| {
                let bytes = fs::metadata(dir.join(&file)).unwrap().len();
                (file, bytes)
            });
            (start.clone(), sized.collect())
        };
        names(&owner).iter().map(sized).collect()
    }

    fn record(&self, starts: &[(u64, &[(&str, u64)])]) -> String {
        let mut text = format!("kestrike-held-memory 1\nboot {}\n", self.boot);
        for (start, files) in starts {
            let (bdf, serial) = (&self.nvme.bdf, &self.nvme.serial);
            text.push_str(&format!("start {start}\nfunction {bdf}\nserial {serial}\n"));
            for (name, bytes) in *files {
                text.push_str(&format!("file {bytes} {name}\n"));
            }
        }
        text.push_str("end\n");
        text
    }
}

const PAGE: u64 = 2_097_152;

const FILES: [(&str, u64); 2] = [("arena", PAGE), (LIBRARY, 4096)];

fn listed(start: &str) -> (String, Vec<(String, u64)>) {
    let files = FILES.map(|(name, bytes)| (name.to_owned(), bytes));
    (start.to_owned(), files.to_vec())
}

fn start(rig: &Rig) -> Start<'_> {
    match rig.admitted(1) {
        Ok(start) => start,
        Err(Unadmitted::Refused(refusal)) => panic!("premise: the start is admitted: {refusal}"),
        Err(Unadmitted::Error(error)) => panic!("premise: the start is admitted: {error}"),
    }
}

fn refusal(rig: &Rig, pages: u64) -> HeldRefusal {
    match rig.admitted(pages) {
        Err(Unadmitted::Refused(refusal)) => refusal,
        Err(Unadmitted::Error(error)) => panic!("the start ended on an error: {error}"),
        Ok(_) => panic!("the start went on"),
    }
}

fn memory(start: &Start<'_>) -> BufferArena<TestPlatform> {
    let files = start.files();
    let arena = inspection_arena(TestPlatform::heap(4096), limits().unwrap(), files).unwrap();
    let made = files.unwrap().made().unwrap();
    made.mapped(LIBRARY, 4096, |_| Ok(())).unwrap();
    arena
}

fn killed(rig: &Rig) {
    let mut start = start(rig);
    let arena = memory(&start);
    start.mark().unwrap();
    (start.opening(&rig.nvme, || Ok::<(), String>(()))).unwrap();
    drop(start);
    release(arena).unwrap();
}

struct Ran {
    at_connect: Option<(Option<String>, Option<String>)>,
    judged: Result<Judged, Unjudged>,
    ended: Result<(), String>,
}

fn ran(rig: &Rig, start: &mut Start<'_>) -> Ran {
    ran_in(rig, start, &mut Vec::new(), false)
}

fn ran_in(rig: &Rig, start: &mut Start<'_>, out: &mut dyn Sink, record_behind: bool) -> Ran {
    let arena = memory(start);
    start.mark().unwrap();
    let env = Environment::detached();
    let (registration, mapped) = registration_tests::registered_counted(&env, &arena);
    let seen = Rc::new(RefCell::new(None));
    let (at, state) = (Rc::clone(&seen), rig.setup.state.clone());
    Scripted::on_connect(Box::new(move || {
        let entry = |name: &str| fs::read_to_string(state.join(name)).ok();
        *at.borrow_mut() = Some((entry(BOOT_MARK_NAME), entry(HELD_RECORD_NAME)));
    }));
    let provenance = Provenance {
        instance: &rig.instance,
        boot: &rig.boot,
    };
    let (host, lock) = (rig.setup.host(), &rig.setup.lock);
    let device = (Named::of(&rig.nvme).unwrap(), None);
    let limits = limits().unwrap();
    let open = || {
        step::<Scripted>(
            host,
            lock,
            registration,
            provenance,
            device,
            limits,
            out,
            reserved,
        )
    };
    let stepped = match record_behind {
        false => start.opening(&rig.nvme, open),
        true => {
            start.attached = true;
            let opened = open();
            start.record(&rig.nvme).unwrap();
            opened
        }
    };
    drop(mapped);
    let judged = stepped.and_then(|stepped| {
        let finish = |watchdog: &_| env.finish(watchdog);
        concluded_for(start, stepped, finish, || release(arena))
    });
    let ended = start.ended();
    let at_connect = seen.borrow_mut().take();
    Ran {
        at_connect,
        judged,
        ended,
    }
}

#[test]
fn a_start_stands_marked_and_recorded_at_its_connect_and_its_clean_end_leaves_no_mark_and_nothing_held()
 {
    let rig = Rig::new("0000:6a:19.1");
    assert_eq!(rig.stands(), (None, None), "premise");
    let mut start = start(&rig);
    let ran = ran(&rig, &mut start);
    let whole = rig.record(&[(0, &FILES)]);
    assert_eq!(
        ran.at_connect,
        Some((Some(rig.boot.clone()), Some(whole))),
        "the mark of the boot and the record at the scripted driver's connect. A start that writes its \
         record behind the open reads no record here"
    );
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
    assert_eq!(
        (rig.stands(), rig.held()),
        ((None, None), Vec::new()),
        "(the mark and the record; the start directories) behind the clean end. A clean end that leaves \
         the mark refuses the boot's next start"
    );
}

#[test]
fn a_start_beside_a_killed_start_goes_on_in_its_own_directory_and_leaves_the_killed_start_s_files()
{
    let rig = Rig::new("0000:6a:19.2");
    killed(&rig);
    let dead = rig.record(&[(0, &FILES)]);
    let left = ((Some(rig.boot.clone()), Some(dead)), vec![listed("0")]);
    assert_eq!((rig.stands(), rig.held()), left, "premise: a killed start");

    let mut next = start(&rig);
    let made = next.files().unwrap().made().unwrap().path().to_owned();
    assert_eq!(
        (made.file_name(), rig.held()),
        (
            Some("1".as_ref()),
            vec![listed("0"), ("1".to_owned(), vec![])]
        ),
        "the next start takes a directory of its own. Two starts that share a directory map one arena \
         file"
    );
    let ran = ran(&rig, &mut next);
    let both = rig.record(&[(0, &FILES), (1, &FILES)]);
    assert_eq!(
        ran.at_connect,
        Some((Some(rig.boot.clone()), Some(both))),
        "the record names both starts at the connect"
    );
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
    assert_eq!(
        (rig.stands(), rig.held()),
        left,
        "behind the next start's clean end the killed start's files, its entry and the mark stand as \
         the kill left them. A start that removes a dead start's files gives their pages back to the \
         pool"
    );
}

#[test]
fn a_file_made_behind_a_killed_start_s_record_stands_through_the_next_start_and_its_clean_end() {
    let rig = Rig::new("0000:6a:1b.0");
    killed(&rig);
    let dead = rig.pool.join(names(&rig.pool).remove(0)).join("0");
    fs::write(dead.join("library-1"), [0; 8192]).unwrap();
    let record = rig.record(&[(0, &FILES)]);
    let later = |name: &str, bytes| (name.to_owned(), bytes);
    let files = vec![
        later("arena", PAGE),
        later(LIBRARY, 4096),
        later("library-1", 8192),
    ];
    let left = (
        (Some(rig.boot.clone()), Some(record)),
        vec![("0".to_owned(), files)],
    );
    assert_eq!(
        (rig.stands(), rig.held()),
        left,
        "premise: the killed start's directory holds a file that its record does not list"
    );

    let mut next = start(&rig);
    let ran = ran(&rig, &mut next);
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
    assert_eq!(
        (rig.stands(), rig.held()),
        left,
        "behind the next start's run and clean end the unlisted file stands at its length beside the \
         listed two, and the record and the mark stand as the kill left them. A start that removes or \
         takes over what the record does not list gives a killed start's pages back to the pool"
    );
}

#[test]
fn a_start_is_refused_in_its_own_words_where_the_memory_behind_the_mark_is_not_shown_held() {
    let pool = |rig: &Rig| rig.pool.display().to_string();
    let reboot = "reboot the host before the next run on this state directory";

    let rig = Rig::new("0000:6a:19.3");
    fs::write(rig.setup.state.join(BOOT_MARK_NAME), &rig.boot).unwrap();
    assert_eq!(
        refusal(&rig, 1).to_string(),
        format!(
            "held memory: the mark of the boot stands, and held-memory names no start of this boot that \
             holds memory behind it; a process may have taken this state directory's device in this \
             boot, and nothing shows its memory held; {reboot}"
        ),
        "a mark with nothing held behind it. A start that goes on here runs beside memory that nothing \
         holds"
    );
    assert_eq!(
        rig.held(),
        Vec::new(),
        "the refused start made no directory"
    );

    let rig = Rig::new("0000:6a:19.4");
    killed(&rig);
    let record = rig.setup.state.join(HELD_RECORD_NAME);
    let whole = fs::read_to_string(&record).unwrap();
    fs::write(&record, &whole[..whole.len() - 1]).unwrap();
    assert_eq!(
        refusal(&rig, 1).to_string(),
        format!(
            "held memory: the record held-memory of the state directory does not read: invalid data; it \
             names the memory that an earlier start of this boot gave its device, and a run starts \
             beside that memory only where the record shows it held; {reboot}, and where this line \
             stands again behind the reboot, remove held-memory from the state directory"
        ),
        "a record cut short by one byte"
    );
    fs::write(&record, &whole).unwrap();
    let dead = rig.pool.join(names(&rig.pool).remove(0)).join("0");
    let file = fs::OpenOptions::new().write(true).open(dead.join("arena"));
    file.unwrap().set_len(PAGE - 1).unwrap();
    assert_eq!(
        refusal(&rig, 1).to_string(),
        format!(
            "held memory: the file arena of start 0 under {} is 2097151 bytes long, and held-memory \
             names it at 2097152 bytes as memory an earlier start of this boot gave its device; the \
             pages it lost are back in the pool; {reboot}",
            pool(&rig)
        ),
        "a file one byte short"
    );
    fs::remove_file(dead.join(LIBRARY)).unwrap();
    fs::remove_file(dead.join("arena")).unwrap();
    assert_eq!(
        refusal(&rig, 1).to_string(),
        format!(
            "held memory: the file arena of start 0 is missing under {}; held-memory names it as memory \
             an earlier start of this boot gave its device, and its pages are back in the pool; {reboot}",
            pool(&rig)
        ),
        "a missing file"
    );
    assert_eq!(
        names(dead.parent().unwrap()),
        ["0"],
        "each refused start made no directory"
    );
    fs::remove_dir(&dead).unwrap();
    let unheld = admitted(rig.setup.host(), &rig.setup.lock, &rig.pool, None, 1);
    let Err(Unadmitted::Refused(gone)) = unheld else {
        panic!("a start that keeps no file went on beside a recorded start with no directory");
    };
    assert_eq!(
        gone.to_string(),
        format!(
            "held memory: the file arena of start 0 is missing under {}; held-memory names it as memory \
             an earlier start of this boot gave its device, and its pages are back in the pool; {reboot}",
            pool(&rig)
        ),
        "a recorded start whose directory is gone, read by a start that keeps no file. A check that \
         reads an absent directory as nothing to check goes on beside memory the pool took back"
    );
}

#[test]
fn a_bound_run_s_attach_stands_marked_and_recorded_at_each_connect_and_its_second_build_drops_the_first_arena_s_file()
 {
    use super::super::SMOKE;
    use super::super::bound::{Attaching, SPDK, Shipped};
    use super::super::bound_tests::shipped;
    use crate::storage::device::connect::stop;
    use crate::storage::device::recorded_serving_attach;
    let rig = Rig::over(recorded_serving_attach("0000:6a:19.5"));
    let mut start = start(&rig);
    start.build().unwrap();
    let made = start.files().unwrap().made().unwrap().clone();
    made.mapped("arena", 8192, |_| Ok(())).unwrap();
    made.mapped(LIBRARY, 4096, |_| Ok(())).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let watch = || {
        let (at, state) = (Rc::clone(&seen), rig.setup.state.clone());
        Scripted::on_connect(Box::new(move || {
            let entry = |name: &str| fs::read_to_string(state.join(name)).ok();
            (at.borrow_mut()).push((entry(BOOT_MARK_NAME), entry(HELD_RECORD_NAME)));
        }));
    };
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut steps = Shipped {
        held: Some(&mut start),
        ..shipped(&rig.setup, &rig.nvme)
    };
    watch();
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = steps
        .attach(&mut registration, SPDK)
        .expect("the first attach");
    drop(stop(disk, registration, SMOKE.patience).expect("the proven stop"));
    let unproven = steps.held.as_deref_mut().unwrap().build();
    assert_eq!(
        (unproven, rig.held()),
        (Err(untold(&made)), two_files()),
        "a second build that hears of no proven stop is refused, and the first arena's file stands"
    );
    steps.stopped(ArenaReleased::behind_stop());
    let rebuilt = steps.held.as_deref_mut().unwrap().build();
    assert_eq!(
        (rebuilt, rig.held()),
        (
            Ok(()),
            vec![("0".to_owned(), vec![(LIBRARY.to_owned(), 4096)])]
        ),
        "behind the word of the proven stop the second build drops the first arena's file and leaves \
         the library's"
    );
    made.mapped("arena", 4096, |_| Ok(())).unwrap();
    let again = steps.held.as_deref_mut().unwrap().build();
    let second_arena = vec![("arena".to_owned(), 4096), (LIBRARY.to_owned(), 4096)];
    assert_eq!(
        (again, rig.held()),
        (Err(untold(&made)), vec![("0".to_owned(), second_arena)]),
        "one told stop permits one unlink: a further build is refused, and the second arena's file stands"
    );
    watch();
    let mut registration = registration_tests::ready(&env, &arena);
    let disk = steps
        .attach(&mut registration, SPDK)
        .expect("the second attach");
    drop(stop(disk, registration, SMOKE.patience).expect("the proven stop"));
    drop(steps);
    let marked = Some(rig.boot.clone());
    let first = rig.record(&[(0, &[("arena", 8192), (LIBRARY, 4096)])]);
    let second = rig.record(&[(0, &[("arena", 4096), (LIBRARY, 4096)])]);
    let attached = (
        (marked.clone(), Some(second.clone())),
        vec![(
            "0".to_owned(),
            vec![("arena".to_owned(), 4096), (LIBRARY.to_owned(), 4096)],
        )],
    );
    assert_eq!(
        seen.take(),
        [(marked.clone(), Some(first)), (marked, Some(second))],
        "the mark and the record at the two connects"
    );
    assert_eq!(
        start.ended(),
        Ok(()),
        "an attached start ends with nothing done"
    );
    assert_eq!(
        (rig.stands(), rig.held()),
        attached,
        "(the mark and the record; the start's files with their lengths) behind the end of a start \
         whose controller is attached. An end that removes a file, the record or the mark there gives \
         out memory a device can write, or leaves it unrecorded"
    );
    start.unattached();
    assert_eq!(start.ended(), Ok(()));
    assert_eq!((rig.stands(), rig.held()), ((None, None), Vec::new()));
}

#[test]
fn a_start_beside_held_files_is_refused_in_its_own_words_where_node_0_has_too_few_free_pages() {
    let rig = Rig::new("0000:6a:19.6");
    let free = |count: &str| {
        let node = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let node = rig.setup.host().sys.join(node);
        fs::create_dir_all(&node).unwrap();
        fs::write(node.join("free_hugepages"), count).unwrap();
    };
    free("0\n");
    drop(start(&rig));
    assert_eq!(
        rig.held(),
        vec![("0".to_owned(), vec![])],
        "a start beside no earlier start's memory goes on at any count, to its arena's own map"
    );
    killed(&rig);
    free("3\n");
    let owner = rig.pool.join(names(&rig.pool).remove(0));
    assert_eq!(
        refusal(&rig, 4).to_string(),
        format!(
            "held memory: node 0 has 3 free 2 MiB hugepages, and this run's arena takes 4 or more; 2 files of \
             2101248 bytes in length stand in {}; the files stay until the host's next boot, and no run \
             removes them; give the pool more pages or reboot the host",
            owner.display()
        ),
        "three free pages for an arena of four, beside a killed start's two files of 2,097,152 and \
         4,096 bytes"
    );
    free("4\n");
    let enough = start(&rig);
    assert_eq!(
        enough.files().unwrap().made().unwrap().number(),
        "2",
        "four free pages admit the start"
    );
}

#[test]
fn negative_control_a_start_that_writes_its_record_behind_its_open_stands_unrecorded_at_the_connect()
 {
    let rig = Rig::new("0000:6a:19.7");
    let mut start = start(&rig);
    let ran = ran_in(&rig, &mut start, &mut Vec::new(), true);
    let found = match ran.at_connect {
        Some((Some(mark), None)) if mark == rig.boot => {
            "the mark of the boot stands at the connect and no record stands beside it"
        }
        Some((_, Some(_))) => "a record stands at the connect",
        _ => "the connect was not seen under the mark",
    };
    assert_eq!(
        found,
        "the mark of the boot stands at the connect and no record stands beside it"
    );
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
}

#[test]
fn negative_control_a_killed_start_s_directory_removed_behind_the_next_start_is_told_by_the_listing()
 {
    let rig = Rig::new("0000:6a:19.0");
    killed(&rig);
    let mut next = start(&rig);
    let ran = ran(&rig, &mut next);
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
    let owner = rig.pool.join(names(&rig.pool).remove(0));
    fs::remove_dir_all(owner.join("0")).unwrap();
    let found = match rig.held()[..] {
        [] => "no start directory stands behind the next start's end",
        _ => "a start directory stands",
    };
    assert_eq!(
        found,
        "no start directory stands behind the next start's end"
    );
}

#[test]
fn the_acceptance_mode_ends_a_start_under_a_mark_with_no_record_at_status_1_with_no_byte_of_output()
{
    use super::super::acceptance::{exit_status, opened};
    let iommu = crate::native::DmaObserved {
        guest_iommu: Some(true),
        vfio_no_iommu: Some(false),
        movable: None,
    };
    for (function, allow_no_iommu) in [(0, false), (1, true)] {
        let rig = Rig::new(&format!("0000:6a:1a.{function}"));
        fs::write(rig.setup.state.join(BOOT_MARK_NAME), &rig.boot).unwrap();
        let provenance = Provenance {
            instance: &rig.instance,
            boot: &rig.boot,
        };
        let device = Named::of(&rig.nvme).unwrap();
        let (host, lock) = (rig.setup.host(), &rig.setup.lock);
        let mut out = Vec::new();
        let ended = opened(
            host,
            lock,
            provenance,
            device,
            allow_no_iommu,
            || iommu,
            &mut out,
        );
        let (status, line) = exit_status(ended);
        let line = line.unwrap_or_default();
        let opening = "kestrike-soak: held memory: the mark of the boot stands, and held-memory names no \
                       start of this boot that holds memory behind it";
        assert_eq!(
            (status, out.len(), line.starts_with(opening)),
            (1, 0, true),
            "allow_no_iommu {allow_no_iommu}: (the exit status; the bytes on standard output; whether the \
             line for standard error opens with the refusal's words): {line}"
        );
        assert_eq!(
            (rig.entry(BOOT_MARK_NAME), rig.held()),
            (Some(rig.boot.clone()), Vec::new()),
            "the mark stands as it stood, and the fixture's pool holds no directory"
        );
    }
}

fn untold(made: &crate::bind::HeldMemory) -> String {
    format!(
        "held memory: the first arena's file in {} stays: no proven stop of its controller is told",
        made.path().display()
    )
}

#[test]
fn a_clean_end_whose_record_stays_has_removed_the_start_s_files_first_and_keeps_the_mark() {
    let rig = Rig::new("0000:6a:1a.7");
    let mut start = start(&rig);
    let arena = memory(&start);
    (start.opening(&rig.nvme, || Ok::<(), String>(()))).unwrap();
    start.unattached();
    release(arena).unwrap();
    assert_eq!(
        (rig.stands(), rig.held()),
        (
            (Some(rig.boot.clone()), Some(rig.record(&[(0, &FILES)]))),
            vec![listed("0")]
        ),
        "premise: the start stands marked and recorded over its two files"
    );
    let at = rig.setup.state.join(HELD_RECORD_NAME);
    fs::remove_file(&at).unwrap();
    fs::create_dir(&at).unwrap();
    let ended = start.ended();
    let refused = ended.as_ref().map_err(|error| {
        let words = "held memory: the record keeps this start: ";
        error.starts_with(words)
    });
    assert_eq!(
        (refused, rig.held(), at.is_dir(), rig.entry(BOOT_MARK_NAME)),
        (Err(true), Vec::new(), true, Some(rig.boot.clone())),
        "(the end, by its opening words; the start directories; whether the entry at the record's name \
         stands; the mark): {ended:?}. An end that drops the record ahead of the files leaves, behind a \
         kill between the two, files that no record names and no later start reads"
    );
}

#[test]
fn a_start_whose_directory_holds_no_file_of_the_native_library_attaches_nothing_and_ends_clean() {
    let rig = Rig::new("0000:6a:1a.6");
    let mut start = start(&rig);
    start.build().unwrap();
    let made = start.files().unwrap().made().unwrap().clone();
    made.mapped("arena", 8192, |_| Ok(())).unwrap();
    start.mark().unwrap();
    let opened = std::cell::Cell::new(0);
    let refused = start.attaching(&rig.nvme, || {
        opened.set(opened.get() + 1);
        Ok::<(), String>(())
    });
    let words = format!(
        "held memory: the native library made no file in {}, whose files are [arena]: its hugepage \
         memory stands outside the start's directory, and the run attaches nothing",
        made.path().display()
    );
    assert_eq!(
        (refused, opened.get(), rig.stands()),
        (Err(words), 0, (Some(rig.boot.clone()), None)),
        "(the attach; the times its open ran; the mark and the record). A start that records the arena \
         alone attaches beside library memory that no file of its directory holds"
    );
    assert_eq!(start.ended(), Ok(()));
    assert_eq!(
        (rig.stands(), rig.held()),
        ((None, None), Vec::new()),
        "the refused start ends as one that attached nothing"
    );
}

fn two_files() -> Listing {
    let files = vec![("arena".to_owned(), 8192), (LIBRARY.to_owned(), 4096)];
    vec![("0".to_owned(), files)]
}

fn built_once<'l>(rig: &'l Rig) -> (Start<'l>, crate::bind::HeldMemory) {
    let mut start = start(rig);
    start.build().unwrap();
    let made = start.files().unwrap().made().unwrap().clone();
    made.mapped("arena", 8192, |_| Ok(())).unwrap();
    made.mapped(LIBRARY, 4096, |_| Ok(())).unwrap();
    (start, made)
}

#[test]
fn a_second_build_ahead_of_any_attach_is_refused_and_the_arena_s_file_stands() {
    let rig = Rig::new("0000:6a:1a.2");
    let (mut start, made) = built_once(&rig);
    assert_eq!(
        (start.build(), rig.held()),
        (Err(untold(&made)), two_files()),
        "a second build of a start that attached nothing and was told of no stop. A build that unlinks \
         wherever no attach stands open gives the mapped arena's pages back"
    );
}

#[test]
fn a_build_behind_a_refused_attach_is_refused_by_the_shipped_steps_and_the_start_ends_clean() {
    use super::super::bound::{Attaching, SPDK, Shipped};
    use super::super::bound_tests::{QUICK_BOUND, shipped};
    use super::super::{SMOKE, SoakConfig};
    use crate::storage::device::{recorded_serving_attach, scripted_attached};
    let bdf = "0000:6a:1a.3";
    let rig = Rig::over(recorded_serving_attach(bdf));
    let (mut start, made) = built_once(&rig);
    let refused = SoakConfig {
        body_cap: usize::MAX,
        ..SMOKE
    };
    let seen = Rc::new(RefCell::new(None));
    let (at, state) = (Rc::clone(&seen), rig.setup.state.clone());
    Scripted::on_connect(Box::new(move || {
        let entry = |name: &str| fs::read_to_string(state.join(name)).ok();
        *at.borrow_mut() = Some((entry(BOOT_MARK_NAME), entry(HELD_RECORD_NAME)));
    }));
    Scripted::unconnected(false);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut steps = Shipped {
        held: Some(&mut start),
        built: (&refused, &QUICK_BOUND, crate::storage::test_recovery()),
        ..shipped(&rig.setup, &rig.nvme)
    };
    let mut registration = registration_tests::ready(&env, &arena);
    let attached = steps.attach(&mut registration, SPDK).map(drop);
    let whole = rig.record(&[(0, &[("arena", 8192), (LIBRARY, 4096)])]);
    assert_eq!(
        (attached.is_err(), scripted_attached(bdf), seen.take()),
        (true, false, Some((Some(rig.boot.clone()), Some(whole)))),
        "premise: the connect was refused behind the mark and the whole record, and left no controller \
         attached: {attached:?}"
    );
    let shape = steps.first_shape();
    let built = steps.build(&shape).map(drop);
    drop(steps);
    drop(registration);
    assert_eq!(
        (built, rig.held()),
        (Err(untold(&made)), two_files()),
        "a build behind a refused attach, through the steps the run ships, ahead of its storage. A \
         refused attach that grants the rebuild reaches the storage's own refusal with the arena's file \
         gone"
    );
    assert_eq!(start.ended(), Ok(()));
    assert_eq!(
        (rig.stands(), rig.held()),
        ((None, None), Vec::new()),
        "an attach that left no controller attached ends clean"
    );
}

#[test]
fn an_attach_asked_while_a_controller_of_the_start_is_attached_is_refused_and_changes_nothing() {
    let rig = Rig::new("0000:6a:1a.4");
    let (mut start, made) = built_once(&rig);
    (start.opening(&rig.nvme, || Ok::<(), String>(()))).unwrap();
    let at_first = rig.stands();
    made.mapped("library-1", 4096, |_| Ok(())).unwrap();
    let opened = std::cell::Cell::new(0);
    let second = start.opening(&rig.nvme, || {
        opened.set(opened.get() + 1);
        Ok::<(), String>(())
    });
    assert_eq!(
        (second.is_err(), opened.get(), rig.stands() == at_first),
        (true, 0, true),
        "(whether the second attach is refused; the times its open ran; whether the mark and the record \
         stand as the first attach left them): {second:?}"
    );
    let three = [("arena", 8192), (LIBRARY, 4096), ("library-1", 4096)];
    let files: Vec<(String, u64)> = three.map(|(name, bytes)| (name.to_owned(), bytes)).to_vec();
    assert_eq!(
        (
            start.build(),
            start.ended(),
            rig.stands() == at_first,
            rig.held()
        ),
        (
            Err(untold(&made)),
            Ok(()),
            true,
            vec![("0".to_owned(), files)]
        ),
        "the refused attach grants no rebuild and no clean end: (a second build; the end; the mark and \
         the record; the directory)"
    );
}

#[test]
fn the_run_s_steps_are_told_of_a_stop_at_one_place_behind_the_stop_the_release_and_the_drain() {
    use crate::oracle::guard_tests::{sources, tokens};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    sources(&root, &root, &mut found);
    let told = "ArenaReleased::behind_stop(";
    let mut callers: Vec<&str> = (found.iter())
        .filter(|(_, text)| text.contains(told))
        .map(|(name, _)| name.as_str())
        .collect();
    callers.sort_unstable();
    assert_eq!(
        callers,
        ["soak/bound.rs", "soak/held_tests.rs"],
        "the sources that make the word of a proven stop: the run's steps, and these cases"
    );
    let (_, source) = (found.iter())
        .find(|(name, _)| name == "soak/bound.rs")
        .unwrap();
    assert_eq!(source.matches(told).count(), 1, "the steps make it once");
    let text = &source[source.find("\npub(super) fn attach_and_drive<").unwrap()..];
    let body = tokens(&text[..text.find("\n}\n").unwrap()]).concat();
    let parts: Vec<&str> = body
        .split("steps.stopped(ArenaReleased::behind_stop());")
        .collect();
    let [ahead, behind] = parts[..] else {
        panic!("the body tells its steps once: {body}");
    };
    let order = [
        "letwatchdog=stop(disk,registration,config.patience)?;",
        "[release(arena),drain(&mutstorage)]",
        "if!cleaned.is_empty(){returnErr(",
    ];
    let at: Vec<Option<usize>> = order.iter().map(|step| ahead.find(step)).collect();
    assert!(
        at.iter().all(Option::is_some) && at.is_sorted(),
        "the stop, the release with the drain, and the return behind a failed one stand ahead of the \
         word, in that order: {at:?}: {ahead}"
    );
    assert!(
        behind.starts_with("let(mutstorage,arena)=steps.build(&selected)?;"),
        "the second build is the next statement: {behind}"
    );
}

#[test]
fn the_registration_s_no_iommu_permission_comes_from_a_start_that_holds_files_and_from_nothing_else()
 {
    use super::super::bound::Shipped;
    use super::super::bound_tests::shipped;
    use crate::native::DmaPolicy;
    use crate::storage::device::recorded_serving_attach;
    let rig = Rig::over(recorded_serving_attach("0000:6a:1a.5"));
    let permits = |allow_no_iommu| DmaPolicy { allow_no_iommu };
    let unheld = admitted(rig.setup.host(), &rig.setup.lock, &rig.pool, None, 1);
    let Ok(mut unheld) = unheld else {
        panic!("premise: a start with no files is admitted");
    };
    let mut held = start(&rig);
    assert_eq!(
        (held.policy(), unheld.policy()),
        (permits(true), permits(false)),
        "(a start that holds files; a start that holds none)"
    );
    fn of<'l>(rig: &'l Rig, held: Option<&mut Start<'l>>) -> DmaPolicy {
        let steps = Shipped {
            held,
            ..shipped(&rig.setup, &rig.nvme)
        };
        steps.policy()
    }
    assert_eq!(
        (
            of(&rig, None),
            of(&rig, Some(&mut unheld)),
            of(&rig, Some(&mut held))
        ),
        (permits(false), permits(false), permits(true)),
        "the shipped steps: (with no start; with a start that holds no files; with a start that holds \
         files)"
    );
    assert_eq!((held.ended(), unheld.ended()), (Ok(()), Ok(())));
    assert_eq!(rig.held(), Vec::new());

    use crate::oracle::guard_tests::tokens;
    let rows = [
        (
            include_str!("bound.rs"),
            "\nimpl<'l, N: Native> Attaching<'l, LinuxPlatform, N> for Shipped<'l, '_, N> {",
            "ArenaRegistration::register(env,arena,self.policy())",
            0,
        ),
        (
            include_str!("acceptance.rs"),
            "\nfn inspected<",
            "ArenaRegistration::register(&env,&arena,start.policy())",
            1,
        ),
    ];
    for (source, head, registers, written) in rows {
        let text = &source[source.find(head).unwrap()..];
        let body = tokens(&text[..text.find("\n}\n").unwrap()]).concat();
        assert_eq!(
            (
                body.matches("ArenaRegistration::register(").count(),
                body.matches(registers).count(),
                body.matches("DmaPolicy{").count()
            ),
            (1, 1, written),
            "{head}: (the registrations in the body; those that take the start's policy; the policies \
             the body writes out, which is the one that the acceptance mode hands its posture's check \
             ahead of the start's admission)"
        );
    }
}

#[test]
fn the_soak_run_ends_a_held_memory_refusal_at_status_1_with_the_refusal_s_own_line() {
    use super::super::bound::{SoakError, soak_status};
    let refusal = HeldRefusal::Unheld {
        stands: String::new(),
    };
    let receipt = Path::new("receipt");
    let (status, line) = soak_status(Err(SoakError::Held(refusal)), receipt);
    assert_eq!(
        (status, line.as_deref()),
        (
            1,
            Some(
                "kestrike-soak: held memory: the mark of the boot stands, and held-memory names no start \
                 of this boot that holds memory behind it; a process may have taken this state \
                 directory's device in this boot, and nothing shows its memory held; reboot the host \
                 before the next run on this state directory"
            )
        ),
        "a run whose start is refused for memory not shown held. A status of 2, as for every other \
         error, tells a caller to read an error where the guide tells it to reboot"
    );
    let (status, _) = soak_status(Err(SoakError::Error("arena".to_owned())), receipt);
    assert_eq!(status, 2, "every other error");
}

#[test]
fn both_soak_sources_lay_the_mark_ahead_of_the_native_environment_s_start() {
    use crate::oracle::guard_tests::tokens;
    let rows = [
        (
            include_str!("bound.rs"),
            "\npub(super) fn bound_run<",
            [
                "posture_admitted(observed,policy)?;",
                "admitted(&Host::system(),lock,pool,files,LEAST_ARENA_PAGES)",
                "steps.held.as_deref_mut().map(Start::mark)",
                "Environment::initialize_reserved(",
            ],
        ),
        (
            include_str!("acceptance.rs"),
            "\nfn inspected<",
            [
                "posture_admitted(observed,DmaPolicy{allow_no_iommu})?;",
                "admitted(host,lock,pool,files,1)",
                "start.mark()",
                "Environment::initialize_held(",
            ],
        ),
    ];
    for (source, head, calls) in rows {
        let text = &source[source.find(head).unwrap()..];
        let body = tokens(&text[..text.find("\n}\n").unwrap()]).concat();
        let counts = calls.map(|call| body.matches(call).count());
        let places = calls.map(|call| body.find(call));
        let ordered = places.windows(2).all(|pair| pair[0] < pair[1]);
        assert_eq!(
            (counts, ordered),
            ([1; 4], true),
            "{head}: (the calls of the posture's check, of the held memory's admission, of the mark's \
             lay and of the environment's start; whether they stand in that order). A body that admits \
             its held memory ahead of the check makes the start's directory under the pool on a host \
             whose posture it then refuses, and a body that starts the environment ahead of the mark \
             lets the library open the allowed functions on a state directory that no mark names"
        );
    }
}

#[test]
fn a_record_beside_a_boot_id_that_does_not_read_refuses_the_start_in_its_own_words() {
    let rig = Rig::new("0000:6a:1b.2");
    fs::write(
        rig.setup.state.join(HELD_RECORD_NAME),
        rig.record(&[(0, &FILES)]),
    )
    .unwrap();
    let host = rig.setup.host();
    fs::remove_file(host.under_root(Path::new("/proc/sys/kernel/random/boot_id"))).unwrap();
    assert_eq!(host.shown_instance_and_boot(), None, "premise: no boot id");
    let refused = match rig.admitted(1) {
        Err(Unadmitted::Refused(refusal)) => Ok(refusal.to_string()),
        Err(Unadmitted::Error(error)) => Err(error),
        Ok(_) => Err("the start went on".to_owned()),
    };
    assert_eq!(
        refused.as_deref(),
        Ok(
            "held memory: the record held-memory of the state directory does not read: the host's boot \
             id does not read, so the record is held to no boot; it names the memory that an earlier \
             start of this boot gave its device, and a run starts beside that memory only where the \
             record shows it held; reboot the host before the next run on this state directory, and \
             where this line stands again behind the reboot, remove held-memory from the state directory"
        ),
        "a record beside a boot id that does not read. A start that reads such a record as another \
         boot's removes the one text that names the memory a device of this boot may still write"
    );
    assert_eq!(
        (rig.entry(HELD_RECORD_NAME).is_some(), rig.held()),
        (true, Vec::new()),
        "(whether the record stands; the start directories) behind the refusal"
    );
}

#[test]
fn a_record_of_an_earlier_boot_is_removed_at_the_start_and_refuses_nothing() {
    let rig = Rig::new("0000:6a:1b.1");
    let this_boot = rig.record(&[(0, &FILES)]);
    let earlier = this_boot.replace(&rig.boot, "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d");
    assert_ne!(earlier, this_boot, "premise: the record names another boot");
    fs::write(rig.setup.state.join(HELD_RECORD_NAME), &earlier).unwrap();
    let admitted = rig.admitted(1);
    let went_on = match &admitted {
        Ok(_) => Ok(()),
        Err(Unadmitted::Refused(refusal)) => Err(refusal.to_string()),
        Err(Unadmitted::Error(error)) => Err(error.clone()),
    };
    assert_eq!(
        (went_on, rig.entry(HELD_RECORD_NAME)),
        (Ok(()), None),
        "(the start beside a record of an earlier boot, whose files the boot emptied; the record \
         behind the admission). A start that reads such a record as this boot's refuses every run \
         behind a reboot for a missing file"
    );
    let Ok(mut start) = admitted else {
        return;
    };
    let ran = ran(&rig, &mut start);
    assert_eq!((ran.judged, ran.ended), (Ok(Judged::Accepted), Ok(())));
    assert_eq!((rig.stands(), rig.held()), ((None, None), Vec::new()));
}

struct Refusing;

impl Sink for Refusing {
    fn print(&mut self, _: String) -> std::io::Result<()> {
        Err(std::io::ErrorKind::StorageFull.into())
    }
}

#[test]
fn a_report_the_output_refused_leaves_nothing_held_behind_a_clean_teardown_and_stays_the_mode_s_error()
 {
    let rig = Rig::new("0000:6a:1b.3");
    let mut refused = start(&rig);
    let ran = ran_in(&rig, &mut refused, &mut Refusing, false);
    let error = Unjudged::Undelivered("standard output: no storage space".to_owned());
    assert_eq!((ran.judged, ran.ended), (Err(error), Ok(())));
    assert_eq!(
        (rig.stands(), rig.held()),
        ((None, None), Vec::new()),
        "(the mark and the record; the start directories) behind a teardown that ended and a report that \
         was not delivered. A mode that reads the report's error as a teardown's leaves its pages out of \
         the pool until the boot"
    );

    let mut unfinished = start(&rig);
    let arena = memory(&unfinished);
    let watchdog = crate::storage::device::connect::teardown_watchdog().unwrap();
    let printed = || {
        Ok::<_, String>(Stepped {
            judged: Judged::Accepted,
            watchdog,
            printed: Ok(()),
        })
    };
    let stepped = unfinished.opening(&rig.nvme, printed).unwrap();
    let judged = concluded_for(
        &mut unfinished,
        stepped,
        |_| Err("unfinished"),
        || panic!("an unfinished environment released its arena"),
    );
    let error = "environment finish: \"unfinished\"".to_owned();
    assert_eq!(
        (judged, unfinished.ended()),
        (Err(Unjudged::Error(error)), Ok(()))
    );
    let whole = rig.record(&[(0, &FILES)]);
    assert_eq!(
        (rig.stands(), rig.held()),
        ((Some(rig.boot.clone()), Some(whole)), vec![listed("0")]),
        "a teardown that did not end keeps the mark, the record and the files behind a delivered report"
    );
    release(arena).unwrap();
}

type AtLast = Option<((Option<String>, Option<String>), Listing, bool)>;

struct Last<'r> {
    rig: &'r Rig,
    seen: &'r RefCell<AtLast>,
}

impl std::io::Write for Last<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl super::super::bound::Concluding for Last<'_> {
    fn conclude(&mut self, _: &str, _: Duration) -> std::io::Result<()> {
        // SAFETY: `raise` targets the calling thread in the test's child process.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        let asked = crate::net::serving::Serving::requested();
        *self.seen.borrow_mut() = Some((self.rig.stands(), self.rig.held(), asked));
        Ok(())
    }
}

#[test]
fn a_run_that_ends_on_an_error_ends_its_start_under_its_guard_and_says_what_that_end_left() {
    exact_child::run(
        "soak::held::tests::a_run_that_ends_on_an_error_ends_its_start_under_its_guard_and_says_what_that_end_left",
        Duration::from_secs(120),
        || {
            use super::super::bound::{Begun, announced, guarded};
            let refused = "attach: refused";
            let kept = "held memory: the record keeps this start: ";
            for (bdf, stuck, said) in [
                ("0000:6a:1b.4", false, refused.to_owned()),
                ("0000:6a:1b.5", true, format!("{refused}; {kept}")),
            ] {
                let rig = Rig::new(bdf);
                let (mut start, _made) = built_once(&rig);
                let attached = start.attaching(&rig.nvme, || Err::<(), _>(refused.to_owned()));
                assert_eq!(attached, Err(refused.to_owned()), "premise");
                assert_eq!(rig.held(), two_files(), "premise: the start's files stand");
                let record = rig.setup.state.join(HELD_RECORD_NAME);
                if stuck {
                    fs::remove_file(&record).unwrap();
                    fs::create_dir(&record).unwrap();
                }
                let seen = RefCell::new(None);
                let receipt = Begun {
                    receipt: Last {
                        rig: &rig,
                        seen: &seen,
                    },
                    begun: true,
                };
                let ended = guarded(
                    receipt,
                    super::super::SMOKE.patience,
                    |(guard, place), _| {
                        *guard = Some(announced(Duration::from_secs(600)));
                        *place = Some(start);
                        attached.map(|()| None)
                    },
                );
                let error = ended.expect_err("the run ended on an error");
                let whole = match stuck {
                    false => error == said,
                    true => error.starts_with(&said) && error.len() > said.len(),
                };
                assert!(
                    whole,
                    "the run's error with the error of its start's end behind it: {error}"
                );
                let marked = stuck.then(|| rig.boot.clone());
                assert_eq!(
                    seen.take(),
                    Some(((marked, None), Vec::new(), true)),
                    "{bdf}: (the mark and the record; the start directories; whether the run's guard took a \
                     SIGTERM) at the receipt's last line. A start that ends behind the guard's drop has its \
                     files there still, and a signal inside that end leaves a mark that asks for a reboot"
                );
            }
        },
    );
}

#[test]
fn a_rebuild_takes_the_arena_out_of_the_record_ahead_of_its_file_s_removal() {
    let rig = Rig::new("0000:6a:1b.6");
    let (mut start, made) = built_once(&rig);
    (start.opening(&rig.nvme, || Ok::<(), String>(()))).unwrap();
    start.stopped(ArenaReleased::behind_stop());
    let arena = made.path().join("arena");
    fs::remove_file(&arena).unwrap();
    fs::create_dir(&arena).unwrap();
    let refused = start.build().expect_err("an unlink of a directory fails");
    let at = made.path().display();
    let words = format!("held memory: the first arena's file in {at} stays: ");
    assert!(refused.starts_with(&words), "{refused}");
    assert_eq!(
        (arena.is_dir(), rig.stands()),
        (
            true,
            (
                Some(rig.boot.clone()),
                Some(rig.record(&[(0, &[(LIBRARY, 4096)])]))
            )
        ),
        "(whether the arena's entry stands; the mark and the record) at a removal that failed. A rebuild \
         that writes behind the removal names, at a kill between the two, a file that is gone"
    );
    fs::remove_dir(&arena).unwrap();
}

const REBUILDING: &str = "soak::held::tests::a_child_rebuilds_its_arena_and_waits_for_its_kill";
const REBUILT_TO: &str = "KESTRIKE_SOAK_REBUILT_TO";

#[test]
fn a_child_rebuilds_its_arena_and_waits_for_its_kill() {
    if !exact_child::is_child(REBUILDING) {
        return;
    }
    exact_child::report(&exact_child::entered(REBUILDING));
    let rig = Rig::new("0000:6a:1b.7");
    let (mut start, made) = built_once(&rig);
    (start.opening(&rig.nvme, || Ok::<(), String>(()))).unwrap();
    start.stopped(ArenaReleased::behind_stop());
    start.build().unwrap();
    if std::env::var_os(REBUILT_TO).is_some_and(|to| to == "arena") {
        made.mapped("arena", 4096, |_| Ok(())).unwrap();
    }
    for place in [&rig.setup.state, &rig.pool, &rig.setup.host().root] {
        exact_child::report(&format!("place {}", place.display()));
    }
    std::thread::sleep(Duration::from_secs(60));
    panic!("no kill came");
}

#[test]
fn a_start_killed_inside_its_rebuild_leaves_a_record_that_the_next_start_goes_on_beside() {
    let library = (LIBRARY.to_owned(), 4096);
    for (to, files) in [
        ("none", vec![library.clone()]),
        ("arena", vec![("arena".to_owned(), 4096), library.clone()]),
    ] {
        let mut child = ExactChild::spawn(REBUILDING, &[(REBUILT_TO, OsStr::new(to))])
            .expect("premise: the child starts");
        let until = Instant::now() + Duration::from_secs(50);
        let mut places = Vec::new();
        while places.len() < 3 {
            let Some(report) = child.next_report(until) else {
                break;
            };
            places.extend(report.strip_prefix("place ").map(PathBuf::from));
        }
        let outcome = child.kill();
        let [state, pool, root] = &places[..] else {
            panic!("the child names its three places: {places:?}: {outcome:?}");
        };
        let killed = matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGKILL,
                ..
            }
        );
        assert!(killed, "{outcome:?}");

        let lock = OwnerLock::acquire(state).expect("the kill ended the child's owner lock");
        let held = lock.held_start(pool).unwrap().paged(PAGE_BYTES);
        let dead = lock.held_files(pool, OsStr::new("0")).unwrap().unwrap();
        let mut dead: Vec<(String, u64)> = (dead.into_iter())
            .map(|(name, bytes)| (name.into_string().unwrap(), bytes))
            .collect();
        dead.sort();
        let record = lock.held_record().unwrap().unwrap();
        let [entry] = &record.entries[..] else {
            panic!("the record names the one start: {record:?}");
        };
        let admitted = admitted(&host_at(root), &lock, pool, Some(held), 1);
        let went_on = match &admitted {
            Ok(_) => Ok(()),
            Err(Unadmitted::Refused(refusal)) => Err(refusal.to_string()),
            Err(Unadmitted::Error(error)) => Err(error.clone()),
        };
        assert_eq!(
            (went_on, &entry.files, dead),
            (Ok(()), &vec![library.clone()], files),
            "{to}: (the next start; the files the record names; the killed start's files). A record that \
             names the first arena there refuses the next start until a reboot, for memory whose \
             controller had proved its stop"
        );
        drop(admitted);
        drop(lock);
        for made in [state.parent().unwrap(), root] {
            fs::remove_dir_all(made).unwrap();
        }
    }
}

#[test]
fn a_mark_that_holds_no_boot_s_id_ends_the_acceptance_mode_and_a_run_s_admission_at_status_2_on_its_own_line()
 {
    use super::super::acceptance::{exit_status, opened};
    use super::super::bound::{SoakError, soak_status};
    let iommu = crate::native::DmaObserved {
        guest_iommu: Some(true),
        vfio_no_iommu: Some(false),
        movable: None,
    };
    let rig = Rig::new("0000:6a:1c.0");
    fs::write(rig.setup.state.join(BOOT_MARK_NAME), "no boot's id\n").unwrap();
    let provenance = Provenance {
        instance: &rig.instance,
        boot: &rig.boot,
    };
    let device = Named::of(&rig.nvme).unwrap();
    let (host, lock) = (rig.setup.host(), &rig.setup.lock);
    let mut out = Vec::new();
    let mode = exit_status(opened(
        host,
        lock,
        provenance,
        device,
        true,
        || iommu,
        &mut out,
    ));
    let run = match rig.admitted(1) {
        Err(Unadmitted::Error(error)) => {
            soak_status(Err(SoakError::Error(error)), Path::new("receipt"))
        }
        Err(Unadmitted::Refused(refusal)) => panic!("the start was refused: {refusal}"),
        Ok(_) => panic!("the start went on"),
    };
    let line = "kestrike-soak: cell-unstopped holds no boot's id; reboot the host before the next start and \
                remove the file";
    let ended = (2, Some(line.to_owned()));
    assert_eq!(
        (mode, run, out.len()),
        (ended.clone(), ended, 0),
        "(the acceptance mode's exit status and line; the soak run's; the bytes on standard output)"
    );
    assert_eq!(
        (rig.entry(BOOT_MARK_NAME).as_deref(), rig.held()),
        (Some("no boot's id\n"), Vec::new()),
        "the mark stands as it stood, and the pool holds no directory"
    );
}
