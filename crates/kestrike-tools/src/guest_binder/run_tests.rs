//! Beyond the recorded rows, these cases check the [`Run`] sequence, its directory's parent and its
//! record. They also compare the registry's guest class with the inventory and the namespace cases.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::check_tests::{VERSION, args_in, inputs_in};
use super::{Ended, Environment, Outcome, Run, RunFault, Stop, TEST, namespace_ids, remove_tree};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

fn environment(tmpdir: Option<&Path>) -> Environment {
    Environment {
        run_id: Some("7".into()),
        run_attempt: None,
        tmpdir: tmpdir.map(|dir| dir.as_os_str().to_owned()),
        pid: 4242,
        wall: || 0,
    }
}

fn bench(label: &str) -> Scratch {
    let scratch = Scratch::new(label);
    inputs_in(&scratch.0, VERSION);
    let tmp = scratch.0.join("tmp");
    fs::create_dir(&tmp).expect("the parent is made");
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).expect("chmod");
    scratch
}

fn parsed(path: &Path) -> Value {
    json::parse(&fs::read_to_string(path).expect("the file reads")).expect("the file is JSON")
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn items(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("an array, not {other:?}"),
    }
}

/// Cleanup preserves a supervision error. If the supervision returns an outcome, keeping the private
/// directory turns that outcome into a rejection. The supervision receives the sparse backing's path
/// in `argv[26]`, and the file's logical size is 16 MiB.
#[test]
fn the_sequence_ends_by_what_the_supervision_and_the_removal_do() {
    let scratch = bench("guest-ends");
    let deadline = Stop::new(Outcome::Deadline, "the guest outlived its deadline");
    for (refuses, removes) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut run = Run::new(args_in(&scratch.0));
        let ended = run.guest(
            &environment(Some(&scratch.0.join("tmp"))),
            |run, argv| {
                let (path, bytes) = run.record().backing.clone().expect("the backing is named");
                let backing = fs::metadata(path.to_str().expect("UTF-8")).expect("the backing");
                assert_eq!((backing.len(), bytes), (16 << 20, 16 << 20));
                assert!(
                    backing.blocks() * 512 < backing.len(),
                    "no block is written"
                );
                let drive = format!("file={},if=none,id=volume,format=raw", path);
                assert_eq!(argv[26].to_str(), Some(drive.as_str()));
                if refuses {
                    Err(deadline.clone().into())
                } else {
                    Ok(Outcome::Failed)
                }
            },
            |private| {
                if removes {
                    remove_tree(private);
                }
            },
        );
        let (path, _) = run.record().backing.clone().expect("the backing is named");
        let private = Path::new(path.to_str().expect("UTF-8"))
            .parent()
            .expect("a parent");
        assert_eq!(run.record().backing_removed, Some(removes));
        assert_eq!(private.exists(), !removes);
        match (ended, refuses, removes) {
            (Ok(Outcome::Failed), false, true) => {}
            (Err(Ended::Stopped(stop)), false, false) => {
                let kept = format!("the host kept the backing under {}", private.display());
                assert_eq!(stop, Stop::rejected(kept));
            }
            (Err(Ended::Stopped(stop)), true, _) => assert_eq!(stop, deadline),
            (other, _, _) => panic!("refuses {refuses}, removes {removes}: {other:?}"),
        }
        remove_tree(private);
    }
}

/// In a parent that group and others can write, the sticky bit restricts who can rename the private
/// directory.
#[test]
fn a_parent_others_can_rename_entries_in_is_refused_before_the_private_directory() {
    let scratch = bench("guest-parent");
    let tmp = scratch.0.join("tmp");
    for (mode, refused) in [(0o777, true), (0o1777, false)] {
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)).expect("chmod");
        let mut run = Run::new(args_in(&scratch.0));
        let ended = run.guest(&environment(Some(&tmp)), |_, _| Ok(Outcome::Failed), |_| {});
        assert!(run.dir().is_some(), "the run's directory is made first");
        match ended {
            Err(Ended::Stopped(stop)) if refused => {
                let reason = format!(
                    "the private directory cannot be made under {}: group or others can write it \
                     and it has no sticky bit",
                    tmp.display()
                );
                assert_eq!(stop, Stop::rejected(reason));
                assert_eq!(run.record().backing, None);
            }
            Err(Ended::Stopped(stop)) if !refused => {
                assert!(
                    stop.reason()
                        .to_str()
                        .is_some_and(|reason| reason.starts_with("the host kept"))
                );
            }
            other => panic!("mode {mode:o}: {other:?}"),
        }
        let made: Vec<_> = fs::read_dir(&tmp).expect("the parent lists").collect();
        assert_eq!(made.len(), usize::from(!refused));
        made.into_iter()
            .for_each(|entry| remove_tree(&entry.expect("an entry").path()));
        fs::remove_dir_all(run.dir().expect("a directory")).expect("the run's directory");
    }
}

#[test]
fn an_unset_or_empty_tmpdir_names_tmp_as_the_private_directory_parent() {
    let scratch = bench("guest-default-parent");
    for tmpdir in [None, Some(Path::new(""))] {
        let mut run = Run::new(args_in(&scratch.0));
        let ended = run.guest(
            &environment(tmpdir),
            |_, _| Ok(Outcome::Failed),
            remove_tree,
        );
        assert!(matches!(ended, Ok(Outcome::Failed)), "{ended:?}");
        let (path, _) = run.record().backing.clone().expect("the backing is named");
        let path = path.to_str().expect("UTF-8").to_owned();
        assert!(path.starts_with("/tmp/guest-binder-"), "{path}");
        assert_eq!(run.record().backing_removed, Some(true));
        fs::remove_dir_all(run.dir().expect("a directory")).expect("the run's directory");
    }
}

/// `Run::finish` creates `guest.json` exclusively, so an entry at its name is a [`RunFault::Record`].
#[test]
fn finish_writes_guest_json_only_into_the_run_s_directory_and_only_once() {
    let scratch = bench("guest-finish");
    let mut unopened = Run::new(args_in(&scratch.0));
    let finished = unopened
        .finish(Outcome::Rejected, Some(Text::from("refused")))
        .expect("nothing is written");
    assert_eq!((finished.exit, finished.record_line), (2, None));
    assert_eq!(finished.line.to_str(), Some("rejected input: refused"));
    assert!(!scratch.0.join("artifacts").exists());
    for taken in [false, true] {
        let mut run = Run::new(args_in(&scratch.0));
        run.open(&environment(None)).expect("the directory is made");
        let record = run.dir().expect("a directory").join("guest.json");
        if taken {
            fs::write(&record, "taken\n").expect("the name is taken");
        }
        match run.finish(Outcome::Passed, None) {
            Ok(finished) if !taken => {
                let line = format!("record: {}", record.display());
                assert_eq!(
                    finished.record_line.as_ref().and_then(Text::to_str),
                    Some(line.as_str())
                );
                let written = parsed(&record);
                assert_eq!(
                    members(&written).get("outcome"),
                    Some(&Value::String("qualified pass".into()))
                );
            }
            Err(RunFault::Record(path, _)) if taken => assert_eq!(path, record),
            other => panic!("taken {taken}: {other:?}"),
        }
    }
}

static READINGS: AtomicUsize = AtomicUsize::new(0);

fn counted() -> i64 {
    READINGS.fetch_add(1, Ordering::SeqCst);
    41
}

#[test]
fn the_process_environment_holds_this_process_and_the_wall_clock_in_seconds() {
    let environment = Environment::of_process();
    assert_eq!(environment.pid, std::process::id());
    assert_eq!(environment.tmpdir, std::env::var_os("TMPDIR"));
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock stands after the epoch")
        .as_secs();
    let read = u64::try_from((environment.wall)()).expect("a time after the epoch");
    assert!((before..=before + 1).contains(&read), "{before} {read}");
}

#[test]
fn the_wall_clock_is_read_once_and_only_for_a_local_run() {
    let scratch = bench("guest-clock");
    let named = Environment {
        wall: counted,
        ..environment(None)
    };
    Run::new(args_in(&scratch.0)).open(&named).expect("opened");
    assert_eq!(READINGS.load(Ordering::SeqCst), 0);
    let local = Environment {
        run_id: None,
        ..named
    };
    let mut run = Run::new(args_in(&scratch.0));
    run.open(&local).expect("opened");
    assert_eq!(READINGS.load(Ordering::SeqCst), 1);
    let dir = run.dir().expect("a directory").to_path_buf();
    assert_eq!(dir, scratch.0.join("artifacts/local-41-4242-1-guest"));
}

fn checkout(path: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(top.join(path)).expect("the checkout's file reads")
}

/// The registry's guest-privileged rows are the guest case and each namespace case of the inventory
/// under both configurations, and every namespace case is an ignored test with the campaign's cause.
#[test]
fn the_registry_assigns_the_harness_case_to_the_guest_class() {
    let registry = json::parse(&checkout("scripts/test-registry.json")).expect("JSON");
    let rows: Vec<&Object> = items(members(&registry).get("rows"))
        .iter()
        .map(members)
        .collect();
    let text = |value: Option<&Value>| python::repr(value.unwrap_or(&Value::Null));
    let class = |row: &Object, wanted: &str| {
        text(row.get("class")) == python::repr(&Value::String(wanted.into()))
    };
    let guest: BTreeSet<[String; 3]> = rows
        .iter()
        .filter(|row| class(row, "guest-privileged"))
        .map(|row| {
            [
                text(row.get("cfg")),
                text(row.get("target")),
                text(row.get("id")),
            ]
        })
        .collect();
    let inventory = json::parse(&checkout("scripts/test-inventory.json")).expect("JSON");
    let qemu = members(&inventory).get("qemu");
    let ids = namespace_ids(qemu).expect("the inventory names its namespace cases");
    let namespace: BTreeSet<&Text> = ids.iter().collect();
    assert_eq!(namespace.len(), 8);
    let quoted = |text: &str| python::repr(&Value::String(text.into()));
    let expected: BTreeSet<[String; 3]> = ["ordinary", "miri"]
        .into_iter()
        .flat_map(|cfg| {
            std::iter::once(Text::from(TEST))
                .chain(namespace.iter().map(|id| (*id).clone()))
                .map(move |id| {
                    [
                        quoted(cfg),
                        quoted("kestrike"),
                        python::repr(&Value::String(id)),
                    ]
                })
        })
        .collect();
    assert_eq!(guest, expected);
    let source = checkout("crates/kestrike/src/bind/network_tests.rs");
    let cause =
        "needs the disposable QEMU guest namespace campaign with ip, unshare, mount and umount";
    let cases = items(members(qemu.expect("the qemu entry")).get("namespace_cases"));
    for (case, id) in cases.iter().zip(&ids) {
        let id = id.to_str().expect("a UTF-8 id");
        let name = id.rsplit("::").next().expect("an id has a last part");
        let declared = format!("#[test]\n#[ignore = \"{cause}\"]\nfn {name}()");
        assert!(source.contains(&declared), "{id}");
        let positive = match members(case).get("deadline_seconds") {
            Some(Value::Integer(seconds)) => *seconds > json::Integer::from(0u64),
            Some(Value::Float(seconds)) => *seconds > 0.0,
            other => panic!("{id}: a deadline, not {other:?}"),
        };
        assert!(positive, "{id}");
        for row in rows.iter().filter(|row| text(row.get("id")) == quoted(id)) {
            assert_eq!(text(row.get("cause")), quoted(cause), "{id}");
        }
    }
    let hardware: BTreeSet<String> = rows
        .iter()
        .filter(|row| class(row, "hardware-privileged"))
        .map(|row| text(row.get("id")))
        .collect();
    assert!(!hardware.is_empty());
    assert!(!hardware.contains(&quoted(TEST)));
}
