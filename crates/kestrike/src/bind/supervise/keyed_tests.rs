//! The cases of the shell's one read: what it returns over a state directory as a lab host holds it, the
//! class of each refusal, the line the shell says for one, and the owner lock a child finds free at its
//! start. Each case runs in a fresh process of the test executable, as the shell's other cases do, so no
//! other case's fork holds a copy of a lock's descriptor while this one takes or tries the lock.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::Path;

use super::super::OwnerLock;
use super::super::authority::{ASSIGNMENT_READS, KEY_READS};
use super::super::authority_tests::{names_in, private};
use super::super::held_directory::HeldDirectory;
use super::super::mappings_tests;
use super::Stopped;
use super::agent::Sealer;
use super::keyed::{KEPT, Refused, read};
use super::report::REPORT_NAME;
use super::shell::{PLANT, Plant};
use super::tests::{CHILD_DEADLINE, Stage, fixture_pair, instance, supervised_with, until};
use crate::exact_child;
use crate::failover::assignment::{Assignment, AuthenticatedAssignment};
use crate::failover::assignment_tests::{HOST_KEY, sample};
use crate::host::time_namespace::Source;

/// A key the stage's assignment was not signed under.
const OTHER_KEY: [u8; 32] = [0x24; 32];
/// A volume neither the stage's supervision nor its fixture names.
const OTHER_VOLUME: &str = "vol-0fffffffffffffff0";

/// The read over `stage`, as a supervision over it makes it: in the directory the path `state` names when
/// the call opens it, for the instance and the volume the stage's supervision names.
fn keyed(stage: &Stage) -> Result<([u8; 32], AuthenticatedAssignment), Refused> {
    let held = HeldDirectory::open(&stage.state).expect("the state directory's descriptor");
    read(&held, &stage.state, (instance(), stage.volume()))
}

/// Replaces the file `name` of `state` with `bytes`, as a private file.
fn replaced(state: &Path, name: &str, bytes: &[u8]) {
    fs::remove_file(state.join(name)).unwrap();
    private(&state.join(name), bytes);
}

/// The stage's signed assignment with its last byte, a byte of its tag, changed.
fn changed_tag() -> Vec<u8> {
    let mut signed = sample().sign(&HOST_KEY).unwrap();
    *signed.last_mut().expect("a signed assignment") ^= 1;
    signed
}

/// The names of the entries of `state` but the owner lock's file, in name order.
fn entries(state: &Path) -> Vec<String> {
    let mut names = names_in(state);
    names.retain(|name| name != "bind.lock");
    names
}

/// The judge of GUARD-ENDS-AHEAD behind a read: the owner lock of `state` is free.
fn free_behind_the_read(state: &Path) -> Result<(), String> {
    match OwnerLock::acquire(state) {
        Ok(lock) => {
            drop(lock);
            Ok(())
        }
        Err(held) => Err(format!(
            "the owner lock is not free behind the read: {:?}",
            held.kind()
        )),
    }
}

/// Over a state directory as a lab host holds it, the read returns the bytes of `host.key` beside the
/// assignment that verified under them, from one read of the assignment file, leaves no entry but the
/// lock's file, and leaves the owner lock free. Where the state directory's path names no directory, or
/// another one than the held one, the read refuses as the lock's class and makes no lock file in the other
/// directory. A read that returned another key than the file's, that kept its guard, or that took the lock
/// of whatever directory the path names fails here.
#[test]
fn the_read_returns_the_host_key_with_its_verified_assignment_and_leaves_the_owner_lock_free() {
    exact_child::run(
        "bind::supervise::keyed_tests::the_read_returns_the_host_key_with_its_verified_assignment_and_leaves_the_owner_lock_free",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("read-keyed");
            let (stood, reads) = (entries(&stage.state), ASSIGNMENT_READS.get());
            assert_eq!(keyed(&stage), Ok(fixture_pair()));
            assert_eq!(ASSIGNMENT_READS.get() - reads, 1);
            assert_eq!(entries(&stage.state), stood);
            assert_eq!(free_behind_the_read(&stage.state), Ok(()));
            let held = HeldDirectory::open(&stage.state).expect("the state directory's descriptor");
            let named = (instance(), stage.volume());
            let absent = stage.dir.join("absent");
            assert_eq!(read(&held, &absent, named), Err(Refused::Lock));
            let other = Stage::keyed("read-other");
            assert_eq!(read(&held, &other.state, named), Err(Refused::Lock));
            assert!(!other.state.join("bind.lock").exists());
        },
    );
}

/// The control of the judge above: a read that keeps its guard leaves the owner lock held behind it.
#[test]
fn control_a_read_that_keeps_its_guard_fails_the_owner_lock_is_free_behind_the_read() {
    exact_child::run(
        "bind::supervise::keyed_tests::control_a_read_that_keeps_its_guard_fails_the_owner_lock_is_free_behind_the_read",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("read-kept");
            PLANT.set(Some(Plant::KeepsTheGuard));
            assert_eq!(keyed(&stage), Ok(fixture_pair()));
            PLANT.set(None);
            assert_eq!(
                free_behind_the_read(&stage.state),
                Err("the owner lock is not free behind the read: WouldBlock".to_owned())
            );
            drop(KEPT.take());
            assert_eq!(free_behind_the_read(&stage.state), Ok(()));
        },
    );
}

/// One fault of a stage's state directory: what it changes there, and the guard it holds meanwhile.
type Fault<'a> = &'a dyn Fn(&Path) -> Option<OwnerLock>;

/// The faults of a state directory, each with the class the read refuses it as and that class's word: a lock
/// another holder has, an absent and a short host key, an absent assignment, another key than the one the
/// assignment was signed under, a changed byte of the assignment's tag, a signed assignment of another
/// instance than the supervision names, a signed assignment of another volume than the mappings record
/// binds, an assignment and a mappings record that agree on another volume than the supervision names, a
/// mappings record that alone binds another volume than the assignment and the supervision name, an
/// absent mappings record, a mappings record that binds a network interface and no volume, and a directory
/// its group and others can read.
fn faults() -> [(&'static str, Fault<'static>, Refused, &'static str); 13] {
    [
        (
            "a lock another holder has",
            &|state| Some(OwnerLock::acquire(state).expect("the holder's lock")),
            Refused::Lock,
            "lock",
        ),
        (
            "no host key",
            &|state| {
                fs::remove_file(state.join("host.key")).unwrap();
                None
            },
            Refused::Key,
            "host key",
        ),
        (
            "a host key one byte short",
            &|state| {
                replaced(state, "host.key", &HOST_KEY[1..]);
                None
            },
            Refused::Key,
            "host key",
        ),
        (
            "no assignment",
            &|state| {
                fs::remove_file(state.join("assignment")).unwrap();
                None
            },
            Refused::Assignment,
            "assignment",
        ),
        (
            "another key than the assignment's",
            &|state| {
                replaced(state, "host.key", &OTHER_KEY);
                None
            },
            Refused::Verification,
            "verification",
        ),
        (
            "a changed tag",
            &|state| {
                replaced(state, "assignment", &changed_tag());
                None
            },
            Refused::Verification,
            "verification",
        ),
        (
            "an assignment of another instance",
            &|state| {
                let elsewhere = Assignment {
                    instance: "i-0fedcba9876543210".into(),
                    ..sample()
                };
                replaced(state, "assignment", &elsewhere.sign(&HOST_KEY).unwrap());
                None
            },
            Refused::Instance,
            "instance",
        ),
        (
            "an assignment of another volume",
            &|state| {
                let elsewhere = Assignment {
                    volume: OTHER_VOLUME.into(),
                    ..sample()
                };
                replaced(state, "assignment", &elsewhere.sign(&HOST_KEY).unwrap());
                None
            },
            Refused::Volume,
            "volume",
        ),
        (
            "an assignment and a mappings record of another volume than the supervision's",
            &|state| {
                let elsewhere = Assignment {
                    volume: OTHER_VOLUME.into(),
                    ..sample()
                };
                replaced(state, "assignment", &elsewhere.sign(&HOST_KEY).unwrap());
                let mut bound = mappings_tests::sample(None);
                let nvme = bound.nvme.as_mut().expect("the sample's volume");
                nvme.volume = OTHER_VOLUME.into();
                bound.write(&state.join("mappings")).unwrap();
                None
            },
            Refused::Volume,
            "volume",
        ),
        (
            "a mappings record of another volume than the assignment's",
            &|state| {
                let mut bound = mappings_tests::sample(None);
                let nvme = bound.nvme.as_mut().expect("the sample's volume");
                nvme.volume = OTHER_VOLUME.into();
                bound.write(&state.join("mappings")).unwrap();
                None
            },
            Refused::Volume,
            "volume",
        ),
        (
            "no mappings record",
            &|state| {
                fs::remove_file(state.join("mappings")).unwrap();
                None
            },
            Refused::Volume,
            "volume",
        ),
        (
            "a mappings record that binds no volume",
            &|state| {
                let mut interface = mappings_tests::sample(None);
                interface.nvme = None;
                interface.eni = Some(mappings_tests::eni(1));
                interface.write(&state.join("mappings")).unwrap();
                None
            },
            Refused::Volume,
            "volume",
        ),
        (
            "a state directory its group and others can read",
            &|state| {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(state, fs::Permissions::from_mode(0o755)).unwrap();
                None
            },
            Refused::Directory,
            "state directory",
        ),
    ]
}

/// Each fault of a state directory refuses the read as its class, whose text is that class's word, and the
/// read leaves the directory's entries as the fault left them and, once the fault's own holder is gone, the
/// owner lock free. A read that returned a key beside a refused step, that named another step than the one
/// that refused, or that kept its guard behind a refusal fails its row.
#[test]
fn each_fault_of_the_state_directory_refuses_the_read_as_its_class() {
    exact_child::run(
        "bind::supervise::keyed_tests::each_fault_of_the_state_directory_refuses_the_read_as_its_class",
        CHILD_DEADLINE,
        || {
            for (row, fault, class, word) in faults() {
                let stage = Stage::keyed("read-refused");
                let held = fault(&stage.state);
                let stood = entries(&stage.state);
                assert_eq!(keyed(&stage), Err(class), "{row}");
                assert_eq!(class.to_string(), word, "{row}");
                assert_eq!(entries(&stage.state), stood, "{row}");
                drop(held);
                assert_eq!(free_behind_the_read(&stage.state), Ok(()), "{row}");
            }
        },
    );
}

/// The faults a supervision is run behind: a wrong key, a changed tag, an absent key, an absent assignment
/// and a held lock, by their rows of [`faults`].
const SUPERVISED: [&str; 5] = [
    "another key than the assignment's",
    "a changed tag",
    "no host key",
    "no assignment",
    "a lock another holder has",
];

/// One supervision over a keyed stage behind the fault `row` of [`faults`]: the first child exits, the
/// second serves, and the supervision stops at the second start. Returns the stage, what the shell said,
/// the word of the fault's class, and whether the two files' read counts stand at the supervision's end as
/// they stood when the shell asked for its first start's words.
fn supervised_behind(row: &str) -> (Stage, String, &'static str, bool) {
    let rows = faults();
    let (_, fault, _, word) = (rows.iter())
        .find(|(name, ..)| *name == row)
        .expect("a row of the faults");
    let stage = Stage::keyed("read-said");
    let held = fault(&stage.state);
    let reads = || (KEY_READS.get(), ASSIGNMENT_READS.get());
    let at_first = Cell::new(None);
    let ahead = |starts: usize| {
        if starts == 0 {
            at_first.set(Some(reads()));
        }
    };
    let acts = ["exit-1", "serve"];
    let (ended, said) = supervised_with(&stage, &acts, &ahead, |stage| {
        until("the second start", || stage.starts().get(1).cloned());
    });
    drop(held);
    assert!(matches!(ended, Ok(Stopped::Requested)), "{row}: {ended:?}");
    let stood = at_first.get() == Some(reads());
    (stage, said, word, stood)
}

/// The judge of a refused read's supervision: no entry stands at the report file's name.
fn no_report_stands(stage: &Stage) -> Result<(), String> {
    match fs::symlink_metadata(stage.state.join(REPORT_NAME)) {
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(()),
        looked => Err(format!(
            "a report file stands behind a refused read: {}",
            looked.map_or_else(
                |error| error.to_string(),
                |entry| format!("{} bytes", entry.len())
            )
        )),
    }
}

/// A refused read changes nothing of a supervision but one line: for a wrong key, a changed tag, an absent
/// key, an absent assignment and a held lock, the shell says `agent none:` with the refusal's class once,
/// starts its child, restarts behind that child's end, forwards the stop and ends as asked, with the two
/// starts and the two ends in its record and no report file in the state directory, and the two files'
/// read counts stand at the supervision's end as they stood when the shell asked for its first start's
/// words. A shell that ended on the refusal would start no child, one that read again at the restart would
/// raise a count or say the line twice, and one that said nothing would leave its operator no word of it.
#[test]
fn a_refused_read_is_said_in_one_line_and_the_child_is_supervised_as_any_other() {
    exact_child::run(
        "bind::supervise::keyed_tests::a_refused_read_is_said_in_one_line_and_the_child_is_supervised_as_any_other",
        CHILD_DEADLINE,
        || {
            for row in SUPERVISED {
                let (stage, said, word, reads_stood) = supervised_behind(row);
                assert_eq!(
                    said,
                    format!("kestrike-owner: supervise: agent none: {word}\n"),
                    "{row}"
                );
                assert!(reads_stood, "{row}: a read behind the first start's words");
                assert_eq!(stage.starts().len(), 2, "{row}");
                let record = stage.record();
                let [first, _, ended_first, second, _, ended_second] = &record[..] else {
                    panic!("{row}: six lines: {record:#?}");
                };
                assert!(first.starts_with("start "), "{row}: {first}");
                assert!(
                    ended_first.ends_with(" exit=1 label=none"),
                    "{row}: {ended_first}"
                );
                assert!(second.starts_with("start "), "{row}: {second}");
                assert!(
                    ended_second.ends_with(" exit=0 label=stopped"),
                    "{row}: {ended_second}"
                );
                assert_eq!(no_report_stands(&stage), Ok(()), "{row}");
            }
        },
    );
}

/// A host key with no assignment gives a supervision no agent. Over a state directory as a lab host's `init`
/// with `none` leaves it, the host key with no record and no assignment, the read refuses as the
/// assignment's class and leaves the entry and the owner lock as they stood, and a supervision says
/// `agent none: assignment` once, supervises its child as any other and writes no report file. That is the
/// end a supervision has today behind an absent assignment, and the case holds the directory of a host key
/// alone to it: a read that took the key without its assignment for a host's whole identity, and a shell
/// that sealed a report under it, fail here.
#[test]
fn a_host_key_with_no_record_and_no_assignment_gives_a_supervision_no_agent_and_no_report() {
    exact_child::run(
        "bind::supervise::keyed_tests::a_host_key_with_no_record_and_no_assignment_gives_a_supervision_no_agent_and_no_report",
        CHILD_DEADLINE,
        || {
            let alone = |tag: &str| {
                let stage = Stage::keyed(tag);
                for name in ["assignment", "mappings"] {
                    fs::remove_file(stage.state.join(name)).unwrap();
                }
                assert_eq!(entries(&stage.state), ["host.key"]);
                stage
            };
            let stage = alone("read-key-alone");
            assert_eq!(keyed(&stage), Err(Refused::Assignment));
            assert_eq!(entries(&stage.state), ["host.key"]);
            assert_eq!(free_behind_the_read(&stage.state), Ok(()));

            let stage = alone("said-key-alone");
            let acts = ["exit-1", "serve"];
            let (ended, said) = supervised_with(&stage, &acts, &|_| (), |stage| {
                until("the second start", || stage.starts().get(1).cloned());
            });
            assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
            assert_eq!(said, "kestrike-owner: supervise: agent none: assignment\n");
            assert_eq!(stage.starts().len(), 2);
            assert_eq!(no_report_stands(&stage), Ok(()));
        },
    );
}

/// The control of the judge above: a shell that builds its agent ahead of the verification, from a key and
/// an assignment the state directory's files did not give it, says no refusal, seals at its first turn and
/// writes the report file, behind each of the five faults.
#[test]
fn control_a_shell_that_builds_its_agent_ahead_of_the_verification_fails_no_report_stands() {
    exact_child::run(
        "bind::supervise::keyed_tests::control_a_shell_that_builds_its_agent_ahead_of_the_verification_fails_no_report_stands",
        CHILD_DEADLINE,
        || {
            for row in SUPERVISED {
                PLANT.set(Some(Plant::BuildsUnverified));
                let (stage, said, ..) = supervised_behind(row);
                PLANT.set(None);
                assert_eq!(said, "", "{row}");
                let stands = no_report_stands(&stage).expect_err("a report file");
                assert!(
                    stands.starts_with("a report file stands behind a refused read: "),
                    "{row}: {stands}"
                );
            }
        },
    );
}

/// The history of a restart under the owner lock: the first child takes the owner lock at its start and
/// exits, and the second takes it at its start and serves until the stop. Returns what the shell said, the
/// counts of the reads of the host key's file and of the assignment file the supervision made, and those
/// counts as they stood when the shell asked for its first start's words, which is ahead of that start's
/// launch.
fn restarted_under_the_lock(stage: &Stage) -> (String, [usize; 2], Option<[usize; 2]>) {
    let before = [KEY_READS.get(), ASSIGNMENT_READS.get()];
    let reads = || {
        [
            KEY_READS.get() - before[0],
            ASSIGNMENT_READS.get() - before[1],
        ]
    };
    let at_first = Cell::new(None);
    let ahead = |starts: usize| {
        if starts == 0 {
            at_first.set(Some(reads()));
        }
    };
    let acts = ["lock:exit-1", "lock:serve"];
    let (ended, said) = supervised_with(stage, &acts, &ahead, |stage| {
        until("the second start", || stage.starts().get(1).cloned());
    });
    assert!(matches!(ended, Ok(Stopped::Requested)), "{ended:?}");
    (said, reads(), at_first.get())
}

/// The judge of GUARD-ENDS-AHEAD over a supervision: each child the stage started held the owner lock at its
/// start.
fn each_child_took_the_owner_lock(stage: &Stage) -> Result<(), String> {
    let locked: Vec<u64> = (stage.text("locked").lines())
        .map(|line| line.parse().expect("an incarnation"))
        .collect();
    let missed = (stage.starts().iter()).position(|began| !locked.contains(&began.incarnation));
    match missed {
        None => Ok(()),
        Some(at) => Err(format!(
            "the child of start {} did not take the owner lock at its start",
            at + 1
        )),
    }
}

/// A child that takes the owner lock at its start succeeds, at the first start and at the restart, and the
/// restart repeats nothing of the read: the supervision has read the host key's file and the assignment
/// file once each when it asks for its first start's words, and once each at its end, and says nothing, its
/// agent built. A shell that read behind its first launch would count none at that start, and one that
/// read either file again at a start would count two of it.
#[test]
fn a_child_takes_the_owner_lock_at_each_start_and_a_restart_repeats_no_read() {
    exact_child::run(
        "bind::supervise::keyed_tests::a_child_takes_the_owner_lock_at_each_start_and_a_restart_repeats_no_read",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("read-lock");
            let (said, reads, at_first) = restarted_under_the_lock(&stage);
            assert_eq!(said, "");
            assert_eq!(stage.starts().len(), 2);
            assert_eq!(each_child_took_the_owner_lock(&stage), Ok(()));
            assert_eq!((at_first, reads), (Some([1, 1]), [1, 1]));
        },
    );
}

/// The control of the judge above: under a shell whose read keeps its guard across the starts, the first
/// child's acquisition is refused.
#[test]
fn control_a_shell_that_keeps_the_guard_across_a_start_fails_each_child_took_the_owner_lock() {
    exact_child::run(
        "bind::supervise::keyed_tests::control_a_shell_that_keeps_the_guard_across_a_start_fails_each_child_took_the_owner_lock",
        CHILD_DEADLINE,
        || {
            let stage = Stage::keyed("read-guard");
            PLANT.set(Some(Plant::KeepsTheGuard));
            let (said, ..) = restarted_under_the_lock(&stage);
            PLANT.set(None);
            drop(KEPT.take());
            assert_eq!(said, "");
            assert_eq!(
                each_child_took_the_owner_lock(&stage),
                Err("the child of start 1 did not take the owner lock at its start".to_owned())
            );
        },
    );
}

/// The agent's construction refuses a process outside the initial time namespace as the class `time
/// namespace`, behind a read that passed, and the three classes a construction refuses as read as their
/// words. A construction that named another class for that refusal, or a class under another word, would
/// have the shell say a line that names the wrong cause.
#[test]
fn the_agent_s_construction_refuses_a_foreign_time_namespace_as_its_class() {
    let (key, assignment) = fixture_pair();
    let foreign = Source::reading(4_026_531_835);
    let refused = Sealer::new(&key, &assignment, &foreign).err();
    assert_eq!(refused, Some(Refused::TimeNamespace));
    let words = [
        (Refused::TimeNamespace, "time namespace"),
        (Refused::Watch, "watch"),
        (Refused::Nonce, "nonce"),
    ];
    for (class, word) in words {
        assert_eq!(class.to_string(), word);
    }
}
