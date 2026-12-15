//! Beyond the recorded rows, these cases check the [`Run`] sequence, its directory's parent and its
//! record. They also compare the registry's guest class with the inventory and the namespace cases.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use super::check_tests::{
    BARE_ROLE, ENOEXEC_ROLE, STOPPED_ROLE, TRACE_CASE_ROLE, VERSION, args_in, inputs_in, restarted,
};
use super::run::{abspath, parent_named, seconds_since_epoch};
use super::{
    Ended, Environment, Outcome, Record, Run, RunFault, Stop, TEST, namespace_ids, remove_tree,
    wall_seconds,
};
use crate::chaos_replay::effective_user;
use crate::fixtures::tests::script;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::restart::started_again;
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
/// in `argv[26]`; the file's logical size is 16 MiB, it reads as zeros, and it holds no more blocks
/// than a file of that size made beside the scratch's inputs with no byte written.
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
                let named = path.to_str().expect("UTF-8");
                let backing = fs::metadata(named).expect("the backing");
                assert_eq!((backing.len(), bytes), (16 << 20, 16 << 20));
                let control = scratch.0.join("control");
                let made = fs::File::create_new(&control).expect("the control is made");
                made.set_len(16 << 20).expect("the control is sized");
                let allocated = made.metadata().expect("the control's status").blocks();
                fs::remove_file(&control).expect("the control is removed");
                assert!(backing.blocks() <= allocated, "{} blocks", backing.blocks());
                let read = fs::read(named).expect("the backing reads");
                assert!(
                    read.iter().all(|byte| *byte == 0),
                    "the backing reads as zeros"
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
    assert_eq!(parent_named(None), "/tmp");
    assert_eq!(parent_named(Some(OsStr::new(""))), "/tmp");
    assert_eq!(parent_named(Some(OsStr::new("rel/dir"))), "rel/dir");
}

#[test]
fn abspath_joins_a_relative_path_to_the_working_directory_and_normalizes_it() {
    let here = std::env::current_dir().expect("the working directory");
    assert_eq!(
        abspath(Path::new("a/./b/../c")).expect("absolute"),
        here.join("a/c")
    );
    assert_eq!(
        abspath(Path::new("/x//y/../z/")).expect("absolute"),
        Path::new("/x/z")
    );
}

/// A lookup of the private directory that fails with `EACCES` reads as removed, though the
/// directory stands. The superuser passes the lookup, so the case returns early under it.
#[test]
fn a_failed_lookup_of_the_private_directory_reads_as_removed() {
    if effective_user() == 0 {
        return;
    }
    let scratch = bench("guest-lookup");
    let tmp = scratch.0.join("tmp");
    let mut run = Run::new(args_in(&scratch.0));
    let ended = run.guest(
        &environment(Some(&tmp)),
        |_, _| Ok(Outcome::Failed),
        |_| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o000)).expect("chmod"),
    );
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).expect("chmod");
    assert!(matches!(ended, Ok(Outcome::Failed)), "{ended:?}");
    assert_eq!(run.record().backing_removed, Some(true));
    let stands: Vec<_> = fs::read_dir(&tmp).expect("the parent lists").collect();
    assert_eq!(stands.len(), 1);
}

/// `remove_tree` leaves a symbolic link at the private directory's name. A link to a directory
/// keeps the backing and draws the kept-backing refusal; a link to nothing reads as removed.
#[test]
fn a_link_at_the_private_directory_s_name_stays() {
    let scratch = bench("guest-link");
    for live in [true, false] {
        let moved = scratch.0.join("moved");
        let mut run = Run::new(args_in(&scratch.0));
        let ended = run.guest(
            &environment(Some(&scratch.0.join("tmp"))),
            |_, _| Ok(Outcome::Passed),
            |private| {
                fs::rename(private, &moved).expect("the directory moves");
                if !live {
                    remove_tree(&moved);
                }
                std::os::unix::fs::symlink(&moved, private).expect("ln");
                remove_tree(private);
            },
        );
        let (path, _) = run.record().backing.clone().expect("the backing is named");
        let private = Path::new(path.to_str().expect("UTF-8"))
            .parent()
            .expect("a parent")
            .to_path_buf();
        let link = fs::symlink_metadata(&private).expect("the link stands");
        assert!(link.file_type().is_symlink());
        assert_eq!(run.record().backing_removed, Some(!live));
        assert_eq!(moved.join("volume.raw").is_file(), live);
        match ended {
            Err(Ended::Stopped(stop)) if live => {
                let kept = format!("the host kept the backing under {}", private.display());
                assert_eq!(stop, Stop::rejected(kept));
            }
            Ok(Outcome::Passed) if !live => {}
            other => panic!("live {live}: {other:?}"),
        }
        fs::remove_file(&private).expect("the link is removed");
        remove_tree(&moved);
        fs::remove_dir_all(run.dir().expect("a directory")).expect("the run's directory");
    }
}

/// A panic of the supervision resumes behind one call of the removal, which removes the backing.
/// `resume_unwind` starts the unwind without the panic hook, which would print its report.
#[test]
fn a_panic_of_the_supervision_resumes_behind_the_removal() {
    let scratch = bench("guest-panic");
    let removals = AtomicUsize::new(0);
    let mut run = Run::new(args_in(&scratch.0));
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        run.guest(
            &environment(Some(&scratch.0.join("tmp"))),
            |_, _| resume_unwind(Box::new("the supervision panics")),
            |private| {
                removals.fetch_add(1, Ordering::SeqCst);
                remove_tree(private);
            },
        )
    }));
    let payload = unwound.expect_err("the panic resumes");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the supervision panics")
    );
    assert_eq!(removals.load(Ordering::SeqCst), 1);
    assert_eq!(run.record().backing_removed, Some(true));
    let left: Vec<_> = fs::read_dir(scratch.0.join("tmp"))
        .expect("lists")
        .collect();
    assert!(left.is_empty());
}

/// A panic of the removal resumes behind the lookup that sets `backing_removed`, and where the
/// supervision panicked as well, the supervision's payload resumes.
#[test]
fn a_panic_of_the_removal_yields_to_one_of_the_supervision() {
    let scratch = bench("guest-removal-panic");
    for (supervision_panics, payload) in [
        (true, "the supervision panics"),
        (false, "the removal panics"),
    ] {
        let mut run = Run::new(args_in(&scratch.0));
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            run.guest(
                &environment(Some(&scratch.0.join("tmp"))),
                |_, _| {
                    if supervision_panics {
                        resume_unwind(Box::new("the supervision panics"))
                    }
                    Ok(Outcome::Failed)
                },
                |private| {
                    remove_tree(private);
                    resume_unwind(Box::new("the removal panics"))
                },
            )
        }));
        let resumed = unwound.expect_err("a panic resumes");
        assert_eq!(resumed.downcast_ref::<&str>(), Some(&payload));
        assert_eq!(run.record().backing_removed, Some(true));
    }
    assert_eq!(
        fs::read_dir(scratch.0.join("tmp")).expect("lists").count(),
        0
    );
}

/// `Bomb`'s drop starts an unwind, which aborts the process where it runs inside another unwind.
struct Bomb;

impl Drop for Bomb {
    fn drop(&mut self) {
        resume_unwind(Box::new("the removal's payload is dropped"))
    }
}

#[test]
fn a_removal_payload_whose_drop_panics_leaves_the_supervision_s_panic_to_the_caller() {
    let scratch = bench("guest-bomb");
    let mut run = Run::new(args_in(&scratch.0));
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        run.guest(
            &environment(Some(&scratch.0.join("tmp"))),
            |_, _| resume_unwind(Box::new("the supervision panics")),
            |private| {
                remove_tree(private);
                resume_unwind(Box::new(Bomb))
            },
        )
    }));
    let resumed = unwound.expect_err("a panic resumes");
    assert_eq!(
        resumed.downcast_ref::<&str>(),
        Some(&"the supervision panics")
    );
    assert_eq!(run.record().backing_removed, Some(true));
}

#[test]
fn the_digests_read_the_paths_behind_the_version_s_capture() {
    let scratch = bench("guest-digest");
    for name in ["other-kernel", "other-initrd"] {
        fs::write(scratch.0.join(name), name).expect("the replacement is written");
    }
    let moves = "d=\"${0%/*}\"\n/usr/bin/mv \"$d/other-kernel\" \"$d/bzImage\"\n\
                 /usr/bin/mv \"$d/other-initrd\" \"$d/initrd.img\"\n";
    script(
        &scratch.0.join("qemu"),
        &format!(
            "#!/bin/sh\n{}",
            VERSION.replacen("\necho", &format!("\n{moves}echo"), 1)
        ),
    );
    let qemu = fs::read(scratch.0.join("qemu")).expect("the stand-in reads");
    let mut run = Run::new(args_in(&scratch.0));
    let tmp = scratch.0.join("tmp");
    let ended = run.guest(
        &environment(Some(&tmp)),
        |_, _| Ok(Outcome::Failed),
        remove_tree,
    );
    assert!(matches!(ended, Ok(Outcome::Failed)), "{ended:?}");
    let inputs = run
        .record()
        .inputs
        .as_ref()
        .expect("the inputs are recorded");
    let digests: Vec<(&str, &str)> = inputs
        .iter()
        .map(|input| (input.name, input.sha256.as_str()))
        .collect();
    let expected = [
        python::hexdigest(&qemu),
        python::hexdigest(b"other-kernel"),
        python::hexdigest(b"other-initrd"),
    ];
    assert_eq!(
        digests,
        [
            ("qemu", expected[0].as_str()),
            ("kernel", expected[1].as_str()),
            ("initrd", expected[2].as_str())
        ]
    );
}

/// A kernel that the version's stand-in removes fails at the digest's open, and one it replaces by
/// a directory or by a link to `/dev/null` fails the regular-file check after opening; each is a
/// refused harness resource before the run makes its directory or starts the supervision.
#[test]
fn a_kernel_gone_by_the_digest_is_a_refused_harness_resource() {
    let device = io::Error::new(
        io::ErrorKind::InvalidInput,
        "the opened file is no regular file",
    );
    for (step, refused) in [
        (
            "/usr/bin/rm \"$d/bzImage\"",
            io::Error::from_raw_os_error(libc::ENOENT),
        ),
        (
            "/usr/bin/rm \"$d/bzImage\" && /usr/bin/mkdir \"$d/bzImage\"",
            io::Error::from_raw_os_error(libc::EISDIR),
        ),
        (
            "/usr/bin/rm \"$d/bzImage\" && /usr/bin/ln -s /dev/null \"$d/bzImage\"",
            device,
        ),
    ] {
        let scratch = bench("guest-gone");
        let steps = format!("\nd=\"${{0%/*}}\"\n{step}\necho");
        script(
            &scratch.0.join("qemu"),
            &format!("#!/bin/sh\n{}", VERSION.replacen("\necho", &steps, 1)),
        );
        let mut run = Run::new(args_in(&scratch.0));
        let tmp = scratch.0.join("tmp");
        let ended = run.guest(
            &environment(Some(&tmp)),
            |_, _| panic!("{step}: the supervision starts"),
            |_| {},
        );
        let Err(Ended::Stopped(stop)) = ended else {
            panic!("{step}: the kernel is refused: {ended:?}");
        };
        assert_eq!(stop, Stop::resource(&refused), "{step}");
        assert!(
            run.dir().is_none() && !scratch.0.join("artifacts").exists(),
            "{step}"
        );
    }
}

fn closed_failing_at(file: fs::File, name: &str) -> io::Result<()> {
    let named = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    crate::fixtures::close(file)?;
    if named.file_name() == Some(OsStr::new(name)) {
        Err(io::Error::from_raw_os_error(libc::EIO))
    } else {
        Ok(())
    }
}

/// A close that returns `EIO` for the initrd refuses before the run's directory, for the backing
/// before the supervision with the private directory removed, and for `guest.json` is a
/// `RunFault::Record` with that error.
#[test]
fn a_failed_close_is_refused_at_the_file_it_closed() {
    let scratch = bench("guest-close");
    let tmp = scratch.0.join("tmp");
    let eio = Stop::resource(&io::Error::from_raw_os_error(libc::EIO));
    let mut run = Run::new(args_in(&scratch.0));
    run.close = |file| closed_failing_at(file, "initrd.img");
    let ended = run.guest(&environment(Some(&tmp)), |_, _| Ok(Outcome::Failed), |_| {});
    assert!(
        matches!(ended, Err(Ended::Stopped(ref stop)) if *stop == eio),
        "{ended:?}"
    );
    assert!(run.dir().is_none() && !scratch.0.join("artifacts").exists());
    let mut run = Run::new(args_in(&scratch.0));
    run.close = |file| closed_failing_at(file, "volume.raw");
    let called = Cell::new(false);
    let supervise = |_: &mut Run, _: &[OsString]| {
        called.set(true);
        Ok(Outcome::Failed)
    };
    let ended = run.guest(&environment(Some(&tmp)), supervise, remove_tree);
    assert!(
        matches!(ended, Err(Ended::Stopped(ref stop)) if *stop == eio),
        "{ended:?}"
    );
    assert!(!called.get());
    assert_eq!(run.record().backing_removed, Some(true));
    assert_eq!(fs::read_dir(&tmp).expect("lists").count(), 0);
    let mut run = Run::new(args_in(&scratch.0));
    run.close = |file| closed_failing_at(file, "guest.json");
    run.open(&environment(None)).expect("the directory is made");
    let record = run.dir().expect("a directory").join("guest.json");
    match run.finish(Outcome::Passed, None) {
        Err(RunFault::Record(path, error)) => {
            assert_eq!(path, record);
            assert_eq!(error.raw_os_error(), Some(libc::EIO));
        }
        other => panic!("a failed close of guest.json is a fault: {other:?}"),
    }
}

/// The parent's byte `0xff` reaches the kept-backing refusal as U+DCFF, and `guest.json` writes that
/// reason with one `\udcff` escape.
#[test]
fn a_kept_backing_under_a_parent_that_is_no_utf8_keeps_its_byte() {
    let scratch = bench("guest-kept-bytes");
    let parent = scratch.0.join(OsStr::from_bytes(b"tmp\xff"));
    fs::create_dir(&parent).expect("the parent is made");
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).expect("chmod");
    let mut run = Run::new(args_in(&scratch.0));
    let ended = run.guest(
        &environment(Some(&parent)),
        |_, _| Ok(Outcome::Failed),
        |_| {},
    );
    let Err(Ended::Stopped(stop)) = ended else {
        panic!("the kept backing is refused: {ended:?}");
    };
    let private = fs::read_dir(&parent)
        .expect("lists")
        .next()
        .expect("the private directory stands")
        .expect("an entry")
        .path();
    let mut sentence = b"the host kept the backing under ".to_vec();
    sentence.extend_from_slice(private.as_os_str().as_bytes());
    assert_eq!(*stop.reason(), Text::from_os(OsStr::from_bytes(&sentence)));
    run.finish(stop.outcome(), Some(stop.reason().clone()))
        .expect("guest.json is written");
    let text = fs::read_to_string(run.dir().expect("a directory").join("guest.json"))
        .expect("guest.json reads");
    let reason = text
        .lines()
        .find(|line| line.trim_start().starts_with("\"reason\""))
        .expect("the record holds its reason");
    assert_eq!(reason.matches("\\udcff").count(), 1, "{reason}");
    assert!(!reason.contains("\\\\"), "{reason}");
    remove_tree(&private);
}

/// When the `TMPDIR` path is missing, the refusal's reason holds the path and the lookup's error.
/// The run keeps its directory, `run.record().backing` is `None`, and `finish` writes `guest.json`.
#[test]
fn a_tmpdir_that_names_nothing_is_refused_as_the_private_directory_parent() {
    let scratch = bench("guest-no-parent");
    let missing = scratch.0.join("missing");
    let mut run = Run::new(args_in(&scratch.0));
    let ended = run.guest(
        &environment(Some(&missing)),
        |_, _| Ok(Outcome::Failed),
        |_| {},
    );
    let Err(Ended::Stopped(stop)) = ended else {
        panic!("the parent is refused: {ended:?}");
    };
    let prefix = format!(
        "the private directory cannot be made under {}: ",
        missing.display()
    );
    let reason = stop.reason().to_str().expect("UTF-8").to_owned();
    assert!(
        reason.starts_with(&prefix) && reason.len() > prefix.len(),
        "{reason}"
    );
    assert_eq!(run.record().backing, None);
    run.finish(stop.outcome(), Some(stop.reason().clone()))
        .expect("guest.json is written");
    assert!(run.dir().expect("a directory").join("guest.json").is_file());
}

#[test]
fn a_record_with_no_ready_line_and_no_guest_exit_misses_its_handshake() {
    let record = Record::new(&args_in(Path::new("/scratch")));
    assert_eq!((record.ready.as_ref(), record.guest_exit), (None, None));
    assert_eq!(record.judge(&[]), Outcome::Handshake);
}

const FSIZE_ROLE: &str = "GUEST_FSIZE_STARTED";

/// `set_len` of the backing fails with `EFBIG` under a soft file-size limit of 1 MiB and SIGXFSZ
/// ignored: the run refuses with a harness resource, the supervision does not run, the private
/// directory is removed, and `guest.json` names the backing with no `argv`. Under a soft limit of
/// 64 bytes the write of another run's `guest.json` fails with `EFBIG`, a `RunFault::Record`.
#[test]
fn a_backing_that_cannot_be_sized_is_a_refused_harness_resource() {
    let Some(place) = started_again(FSIZE_ROLE) else {
        return;
    };
    inputs_in(&place, VERSION);
    let tmp = place.join("tmp");
    fs::create_dir(&tmp).expect("the parent is made");
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o700)).expect("chmod");
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) },
        0
    );
    let inherited = limit.rlim_cur;
    limit.rlim_cur = limit.rlim_max.min(1 << 20);
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which refers to a live local. The
    // limit holds for the whole process, the test executable this case's driver started for it alone.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) },
        0
    );
    let called = std::cell::Cell::new(false);
    let mut run = Run::new(args_in(&place));
    let ended = run.guest(
        &environment(Some(&tmp)),
        |_, _| {
            called.set(true);
            Ok(Outcome::Failed)
        },
        remove_tree,
    );
    let Err(Ended::Stopped(stop)) = ended else {
        panic!("the backing is refused: {ended:?}");
    };
    let efbig = io::Error::from_raw_os_error(libc::EFBIG);
    assert_eq!(stop, Stop::resource(&efbig));
    assert!(!called.get());
    assert_eq!(run.record().argv, None);
    assert_eq!(run.record().backing_removed, Some(true));
    assert_eq!(fs::read_dir(&tmp).expect("lists").count(), 0);
    run.finish(stop.outcome(), Some(stop.reason().clone()))
        .expect("guest.json is written");
    let written = parsed(&run.dir().expect("a directory").join("guest.json"));
    let written = members(&written);
    assert!(written.get("backing").is_some());
    assert!(written.get("argv").is_none());
    let cleanup = members(written.get("cleanup").expect("cleanup"));
    assert_eq!(cleanup.get("backing_removed"), Some(&Value::Bool(true)));
    limit.rlim_cur = limit.rlim_max.min(64);
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which refers to a live local.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) },
        0
    );
    let mut small = Run::new(args_in(&place));
    small
        .open(&environment(None))
        .expect("the directory is made");
    let record = small.dir().expect("a directory").join("guest.json");
    match small.finish(Outcome::Failed, None) {
        Err(RunFault::Record(path, error)) => {
            assert_eq!(path, record);
            assert_eq!(error.raw_os_error(), Some(libc::EFBIG));
        }
        other => panic!("a record past the limit is a fault: {other:?}"),
    }
    limit.rlim_cur = inherited;
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which refers to a live local.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) },
        0
    );
}

#[test]
fn the_backing_case_runs_under_a_small_file_size_limit() {
    restarted(
        module_path!(),
        "a_backing_that_cannot_be_sized_is_a_refused_harness_resource",
        FSIZE_ROLE,
        &["--ignore-signal=XFSZ"],
    );
}

const ENVIRONMENT_ROLE: &str = "GUEST_ENVIRONMENT_STARTED";
const ENVIRONMENT_TMPDIR: &str = "GUEST_ENVIRONMENT_TMPDIR";

#[test]
fn the_process_environment_holds_the_values_its_starter_set() {
    if started_again(ENVIRONMENT_ROLE).is_none() {
        return;
    }
    let environment = Environment::of_process();
    assert_eq!(environment.run_id, Some("7".into()));
    assert_eq!(environment.run_attempt, Some(OsString::new()));
    assert!(environment.tmpdir.is_some());
    assert_eq!(environment.tmpdir, std::env::var_os(ENVIRONMENT_TMPDIR));
}

#[test]
fn the_environment_case_runs_under_named_variables() {
    let scratch = Scratch::new("guest-environment");
    let tmpdir = format!("TMPDIR={}", scratch.0.display());
    let expected = format!("{ENVIRONMENT_TMPDIR}={}", scratch.0.display());
    restarted(
        module_path!(),
        "the_process_environment_holds_the_values_its_starter_set",
        ENVIRONMENT_ROLE,
        &[
            "GITHUB_RUN_ID=7",
            "GITHUB_RUN_ATTEMPT=",
            tmpdir.as_str(),
            expected.as_str(),
        ],
    );
}

/// Each role returns early when its start token is missing, so the file-size role leaves the
/// limit of a shared test executable as it stands.
#[test]
fn the_guest_roles_run_only_behind_their_start_tokens() {
    let checks = "kestrike_tools::guest_binder::check_tests";
    for (module, case, role) in [
        (
            module_path!(),
            "a_backing_that_cannot_be_sized_is_a_refused_harness_resource",
            FSIZE_ROLE,
        ),
        (
            module_path!(),
            "the_process_environment_holds_the_values_its_starter_set",
            ENVIRONMENT_ROLE,
        ),
        (
            checks,
            "a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here",
            BARE_ROLE,
        ),
        (checks, "role_of_a_stopped_version", STOPPED_ROLE),
        (
            "kestrike_tools::guest_binder::supervise_tests",
            "supervision_row",
            super::supervise_tests::ROLE,
        ),
        (
            checks,
            "a_version_child_stopped_by_its_trace_is_killed_and_reaped_in_its_role",
            TRACE_CASE_ROLE,
        ),
        (
            checks,
            "a_bare_qemu_name_stops_at_a_path_candidate_the_kernel_refuses",
            ENOEXEC_ROLE,
        ),
    ] {
        crate::restart::runs_its_own_rows(module, case, role, &[], 0);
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
            Err(RunFault::Record(path, _)) if taken => {
                assert_eq!(path, record);
                assert_eq!(fs::read(&record).expect("reads"), b"taken\n");
            }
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
fn the_process_environment_reads_its_three_variables_and_the_wall_clock() {
    let named = Environment::of_lookup(|name| Some(format!("{name} value").into()));
    assert_eq!(named.run_id, Some("GITHUB_RUN_ID value".into()));
    assert_eq!(named.run_attempt, Some("GITHUB_RUN_ATTEMPT value".into()));
    assert_eq!(named.tmpdir, Some("TMPDIR value".into()));
    assert_eq!(named.pid, std::process::id());
    let empty = Environment::of_lookup(|name| (name == "GITHUB_RUN_ATTEMPT").then(OsString::new));
    assert_eq!(
        (empty.run_id, empty.run_attempt, empty.tmpdir),
        (None, Some(OsString::new()), None)
    );
    let environment = Environment::of_process();
    let clock: fn() -> i64 = wall_seconds;
    assert!(std::ptr::fn_addr_eq(environment.wall, clock));
}

/// With a per-request limit of half the byte length of `guest.json`, `finish` returns
/// `RunFault::Memory` before it creates `guest.json`. With a limit two bytes below twice the length
/// of the JSON text, a request that grows the full text for its line feed exceeds the limit, and
/// `finish` writes the text of an unlimited `finish`. The text ends in one line feed.
#[test]
fn finish_returns_a_memory_fault_for_a_text_beyond_its_reservation() {
    let scratch = Scratch::new("guest-memory");
    let made = |name: &str| {
        let mut run = Run::new(super::Args {
            artifacts: scratch.0.join(name),
            ..args_in(&scratch.0)
        });
        run.record_mut().reports = vec!["r".repeat(1000); 16];
        run.open(&environment(None)).expect("the directory is made");
        run
    };
    let mut free = made("free");
    free.finish(Outcome::Failed, None)
        .expect("guest.json is written");
    let written = |run: &Run| fs::read(run.dir().expect("a directory").join("guest.json"));
    let text = written(&free).expect("guest.json reads");
    assert!(text.ends_with(b"}\n"), "one line feed ends the text");
    let mut tight = made("tight");
    let finished = crate::heap::limited(text.len() / 2, || tight.finish(Outcome::Failed, None));
    assert!(matches!(finished, Err(RunFault::Memory(_))), "{finished:?}");
    assert!(written(&tight).is_err());
    let mut roomy = made("roomy");
    let limit = 2 * (text.len() - 1) - 2;
    let finished = crate::heap::limited(limit, || roomy.finish(Outcome::Failed, None));
    assert!(finished.is_ok(), "{finished:?}");
    assert_eq!(written(&roomy).expect("guest.json reads"), text);
}

#[test]
fn each_run_fault_names_its_cause() {
    assert_eq!(
        RunFault::VersionText("standard error").to_string(),
        "the standard error of the version's capture is not UTF-8"
    );
    let taken = io::Error::from_raw_os_error(libc::EEXIST);
    let record = RunFault::Record("/run/guest.json".into(), taken);
    let taken = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        record.to_string(),
        format!("the record /run/guest.json cannot be written: {taken}")
    );
    let value = Value::String(Text::from("text"));
    let unfit = crate::heap::limited(0, || json::try_indented_by_nonfinite(&value, 2))
        .expect_err("no reservation fits");
    assert_eq!(
        RunFault::Memory(unfit).to_string(),
        format!(
            "the record does not fit in memory: {} more bytes do not fit in memory",
            unfit.bytes()
        )
    );
}

#[test]
fn wall_seconds_truncate_toward_zero_on_both_sides_of_the_epoch() {
    let at = |seconds: f64| {
        let span = Duration::from_secs_f64(seconds.abs());
        let time = if seconds < 0.0 {
            UNIX_EPOCH - span
        } else {
            UNIX_EPOCH + span
        };
        seconds_since_epoch(time)
    };
    assert_eq!(at(1_700_000_000.75), 1_700_000_000);
    assert_eq!(at(-0.5), 0);
    assert_eq!(at(-2.5), -2);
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
