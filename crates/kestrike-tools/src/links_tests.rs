//! The anchor path and quote tests run in memory. The file-system tests use scratch directories and
//! exercise swaps, links and write leases at the name of a cited file.

use std::ffi::OsStr;
use std::fs;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::time::{Duration, Instant};

use crate::host_stop::{Disk, Files};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::on_a_network_file_system;
use crate::text::Text;

fn mkfifo(path: &std::path::Path) {
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

/// The path rule refuses an empty path, which normalizes to `.`, and passes `.` itself, which a
/// pure POSIX path keeps as its own normal form.
#[test]
fn the_anchor_path_rule_refuses_the_empty_path_and_passes_one_dot() {
    let spelled = |path: &str| super::anchor::spelled(&Text::from(path));
    assert!(!spelled(""));
    assert!(spelled("."));
    assert!(spelled("crates/planted/item.rs"));
    for path in [
        "./x", "x//y", "x/", "x/./y", "x/.", "/x", "//x", "x/../y", "..",
    ] {
        assert!(!spelled(path), "{path}");
    }
}

#[test]
fn the_places_of_a_quote_overlap_reach_the_last_code_point_and_stop_at_a_longer_quote() {
    let points = |text: &str| text.chars().map(u32::from).collect::<Vec<u32>>();
    let places = |code: &str, quote: &str| {
        let code = points(code);
        super::anchor::places(&code, &code, &points(quote))
    };
    assert_eq!(places("aaa", "aa"), [0, 1]);
    assert_eq!(places("xya", "a"), [2]);
    assert_eq!(places("ab", "abc"), Vec::<usize>::new());
    let (code, masked) = (points("say(\"ok\")"), points("say(\"   )"));
    assert_eq!(
        super::anchor::places(&code, &masked, &points("ok")),
        Vec::<usize>::new()
    );
    assert_eq!(super::anchor::places(&code, &masked, &points("\"ok")), [4]);
}

#[test]
fn model_aliases_open_relative_to_the_tree_even_when_the_expanded_path_is_long() {
    use std::io::Write;
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("model-deep-alias");
    let root = scratch.0.canonicalize().unwrap();
    let tla = root.join("tla");
    fs::create_dir(&tla).unwrap();
    let mut dir = fs::File::open(&tla).unwrap();
    let component = "d".repeat(220);
    let named =
        |dir: &fs::File| std::path::PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let mut expanded = tla.clone();
    for length in [3, 3, 3, 3, 3, 3, 2] {
        let mut target: std::path::PathBuf = std::iter::repeat_n(&component, length).collect();
        target.push(if length == 2 { "." } else { "part" });
        symlink(target, named(&dir).join("part")).unwrap();
        for _ in 0..length {
            expanded.push(&component);
            let child = named(&dir).join(&component);
            fs::create_dir(&child).unwrap();
            dir = fs::File::open(child).unwrap();
        }
    }
    fs::File::create_new(named(&dir).join("Real.tla"))
        .unwrap()
        .write_all(b"Next == TRUE\n")
        .unwrap();
    assert!(expanded.join("Real.tla").as_os_str().as_bytes().len() > libc::PATH_MAX as usize);
    symlink("part/Real.tla", tla.join("Relative.tla")).unwrap();
    symlink(tla.join("part/Real.tla"), tla.join("Absolute.tla")).unwrap();
    symlink("Absolute.tla", tla.join("LaterAbsolute.tla")).unwrap();
    symlink(tla.join("Absolute.tla"), tla.join("TwoAbsolute.tla")).unwrap();
    for leaf in [
        "Relative.tla",
        "Absolute.tla",
        "LaterAbsolute.tla",
        "TwoAbsolute.tla",
    ] {
        let path = format!("tla/{leaf}");
        let file = super::registry::open_model(&root, std::path::Path::new(&path))
            .unwrap_or_else(|error| panic!("{path}: {error}"))
            .unwrap_or_else(|| panic!("{path}: refused as outside the tree"));
        assert_eq!(
            super::registry::model_bytes(file).unwrap(),
            b"Next == TRUE\n",
            "{path}"
        );
    }
    let nested = root.join("short/".repeat(24));
    fs::create_dir_all(&nested).unwrap();
    symlink(nested, named(&dir).join("Rebase")).unwrap();
    fs::File::create_new(root.join("Model.tla"))
        .unwrap()
        .write_all(b"---- MODULE Fixture ----\nA == TRUE\nNext == A\n====\n")
        .unwrap();
    symlink(
        format!("part/Rebase/{}Model.tla", "../".repeat(24)),
        tla.join("Lifecycle.tla"),
    )
    .unwrap();
    let registry = root.join(super::registry::REGISTRY);
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    fs::File::create_new(registry)
        .unwrap()
        .write_all(ABSTRACTED.as_bytes())
        .unwrap();
    recorded(&root, ABSTRACTED_WORDS);
    let case = crate::tla_check::Case::new("deep", "M.cfg", "M", "Lifecycle.tla", &["A"]);
    assert_eq!(
        super::check(&root, &[case], &mut || false),
        super::Outcome::Refused(Vec::new())
    );
    symlink(".", root.join("same")).unwrap();
    symlink(root.join("same/same/Model.tla"), tla.join("Twice.tla")).unwrap();
    let twice = super::registry::open_model(&root, std::path::Path::new("tla/Twice.tla"))
        .unwrap()
        .unwrap();
    assert_eq!(
        super::registry::model_bytes(twice).unwrap(),
        b"---- MODULE Fixture ----\nA == TRUE\nNext == A\n====\n"
    );
    symlink("Cycle", named(&dir).join("Cycle")).unwrap();
    symlink(tla.join("part/Cycle"), tla.join("Cycle.tla")).unwrap();
    assert!(
        super::registry::open_model(&root, std::path::Path::new("tla/Cycle.tla"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn an_absolute_model_alias_preserves_its_directory_marker() {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    let scratch = Scratch::new("model-directory-marker");
    let root = scratch.0.canonicalize().unwrap();
    let regular = root.join("Regular.tla");
    fs::File::create_new(&regular).unwrap();
    symlink(&regular, root.join("plain.tla")).unwrap();
    assert!(
        super::registry::open_model(&root, Path::new("plain.tla"))
            .unwrap()
            .is_some()
    );
    for (alias, marker) in [("slash.tla", "/"), ("dot.tla", "/.")] {
        let mut target = regular.clone().into_os_string();
        target.push(marker);
        symlink(target, root.join(alias)).unwrap();
        symlink(alias, root.join("outer.tla")).unwrap();
        for name in [alias, "outer.tla"] {
            let found = super::registry::open_model(&root, Path::new(name)).unwrap_err();
            assert_eq!(
                found.kind(),
                std::io::ErrorKind::NotADirectory,
                "{name}: {marker}"
            );
        }
        fs::remove_file(root.join("outer.tla")).unwrap();
    }
    symlink("plain.tla/", root.join("relative-slash.tla")).unwrap();
    let opened = |name: &str| super::registry::open_model(&root, Path::new(name));
    assert_eq!(
        opened("relative-slash.tla").unwrap_err().kind(),
        std::io::ErrorKind::NotADirectory
    );
    assert!(
        super::registry::open_model(&root, &regular)
            .unwrap()
            .is_none()
    );
    let directory = root.join("Directory");
    fs::create_dir(&directory).unwrap();
    symlink(root.join("Directory/"), root.join("dir-slash.tla")).unwrap();
    symlink(root.join("Directory/."), root.join("dir-dot.tla")).unwrap();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o400)).unwrap();
    let denied = matches!(fs::metadata(directory.join(".")), Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied);
    let slash = opened("dir-slash.tla");
    let dot = opened("dir-dot.tla");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        super::registry::model_bytes(slash.unwrap().unwrap())
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EISDIR)
    );
    if denied {
        assert_eq!(dot.unwrap_err().raw_os_error(), Some(libc::EACCES));
    }
}

#[test]
fn relative_and_absolute_model_hops_share_the_forty_link_limit() {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    let scratch = Scratch::new("model-link-budget");
    let root = scratch.0.canonicalize().unwrap();
    fs::File::create_new(root.join("model")).unwrap();
    symlink("model", root.join("hop1")).unwrap();
    for n in 2..=40 {
        symlink(format!("hop{}", n - 1), root.join(format!("hop{n}"))).unwrap();
    }
    symlink("hop40", root.join("hop41")).unwrap();
    let opened = |name: &str| super::registry::open_model(&root, Path::new(name));
    assert!(opened("hop40").unwrap().is_some());
    assert_eq!(
        opened("hop41").unwrap_err().raw_os_error(),
        Some(libc::ELOOP)
    );
    symlink(root.join("hop39"), root.join("absolute40")).unwrap();
    symlink(root.join("hop40"), root.join("absolute41")).unwrap();
    assert!(
        super::registry::open_model(&root, Path::new("absolute40"))
            .unwrap()
            .is_some()
    );
    let error = super::registry::open_model(&root, Path::new("absolute41")).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    symlink(root.join("hop38"), root.join("rebase")).unwrap();
    symlink("rebase", root.join("relative40")).unwrap();
    symlink("absolute40", root.join("relative41")).unwrap();
    assert!(
        super::registry::open_model(&root, Path::new("relative40"))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        super::registry::open_model(&root, Path::new("relative41"))
            .unwrap_err()
            .raw_os_error(),
        Some(libc::ELOOP)
    );
}

#[test]
fn a_missing_component_is_reported_after_rebasing_an_absolute_alias() {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    let scratch = Scratch::new("model-absolute-missing");
    let root = scratch.0.canonicalize().unwrap();
    fs::File::create_new(root.join("model")).unwrap();
    for (component, errno) in [
        ("missing".to_owned(), libc::ENOENT),
        ("a".repeat(256), libc::ENAMETOOLONG),
    ] {
        symlink(root.join(component).join("../model"), root.join("alias")).unwrap();
        let error = super::registry::open_model(&root, Path::new("alias")).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(errno));
        fs::remove_file(root.join("alias")).unwrap();
    }
}

#[test]
fn the_confined_opener_forwards_openat2_and_six_native_words() {
    let scratch = Scratch::new("links-openat2-forwarding");
    let dir = fs::File::open(&scratch.0).unwrap();
    let name = c"a-model.tla";
    let result = super::registry::confined_with(
        &dir,
        name,
        libc::O_NONBLOCK,
        libc::RESOLVE_NO_SYMLINKS,
        |number, fd, path, parameters, size, fifth, sixth| {
            assert_eq!(number, libc::SYS_openat2);
            assert_eq!(fd, libc::c_long::from(dir.as_raw_fd()));
            assert_eq!(path as usize, name.as_ptr() as usize);
            assert_eq!(size as usize, size_of::<libc::open_how>());
            assert_eq!((fifth, sixth), (0, 0));
            // SAFETY: `parameters` points to the initialized storage for the synchronous call.
            let how = unsafe { &*(parameters as usize as *const libc::open_how) };
            assert_eq!(
                how.flags,
                u64::from((libc::O_NONBLOCK | libc::O_CLOEXEC).cast_unsigned())
            );
            assert_eq!(how.mode, 0);
            assert_eq!(
                how.resolve,
                libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | libc::RESOLVE_NO_SYMLINKS
            );
            Err(std::io::Error::from_raw_os_error(libc::ENOENT))
        },
    );
    assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::ENOENT));
    for (code, description) in [
        (
            libc::ENOSYS,
            "confined lookup requires openat2 (Linux 5.6 or later)",
        ),
        (libc::EPERM, "confined lookup with openat2 was denied"),
    ] {
        let injected = || std::io::Error::from_raw_os_error(code);
        let error = super::registry::confined_with(&dir, c"model", 0, 0, |_, _, _, _, _, _, _| {
            Err(injected())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), format!("{description}: {}", injected()));
        assert_eq!(error.kind(), injected().kind());
    }
}

#[test]
fn reading_a_regular_model_keeps_its_descriptor_nonblocking() {
    use std::io::Write;
    use std::path::Path;

    let scratch = Scratch::new("model-read-flags");
    let name = Path::new("Regular.tla");
    fs::File::create_new(scratch.0.join(name))
        .unwrap()
        .write_all(b"Next == TRUE\n")
        .unwrap();
    let file = super::registry::open_model(&scratch.0, name)
        .unwrap()
        .unwrap();
    let witness = file.try_clone().unwrap();
    let flags = || {
        // SAFETY: The witness holds the descriptor open through the call.
        let found = unsafe { libc::fcntl(witness.as_raw_fd(), libc::F_GETFL, 0 as libc::c_ulong) };
        assert_ne!(found, -1, "{}", std::io::Error::last_os_error());
        found
    };
    assert_ne!(flags() & libc::O_NONBLOCK, 0, "opened nonblocking");
    assert_eq!(
        super::registry::model_bytes(file).unwrap(),
        b"Next == TRUE\n"
    );
    assert_ne!(flags() & libc::O_NONBLOCK, 0, "read nonblocking");
}

#[test]
fn named_model_and_registry_opens_reject_unusable_entries() {
    const ROLE: &str = "KESTRIKE_LINKS_UNUSABLE_ENTRIES";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "named_model_and_registry_opens_reject_unusable_entries",
            ROLE,
        );
        return;
    }
    let root = &Scratch::new("links-unusable").0;
    let model = std::path::Path::new("Model.tla");
    let path = root.join(model);
    std::os::unix::fs::symlink(root.with_extension("outside"), &path).unwrap();
    assert!(super::registry::open_model(root, model).unwrap().is_none());
    fs::remove_file(&path).unwrap();
    if let Some(lease) = Lease::take(&path, "held model") {
        let mut asked = false;
        let mut retry = || {
            asked = true;
            assert!(lease.breaking());
            lease.give_up();
            false
        };
        let Ok(Ok(Some(file))) =
            super::registry::lease::settled::<_, Text>(&mut retry, crate::process::POLL, || {
                super::registry::open_model(root, model)
            })
        else {
            panic!("the model opens after its lease breaks");
        };
        assert!(asked);
        assert_eq!(super::registry::model_bytes(file).unwrap(), b"held model");
    }
    fs::remove_file(&path).unwrap();
    mkfifo(&path);
    let file = super::registry::open_model(root, model).unwrap().unwrap();
    assert_eq!(
        super::registry::model_bytes(file).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    let registry = root.join(super::registry::REGISTRY);
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    mkfifo(&registry);
    assert!(matches!(super::registry::read(root, &mut || false),
        Err(super::registry::End::Line(line)) if line == "unreadable verification/models/links.json: not a regular file"));
}

#[test]
fn a_nonregular_model_descriptor_supplies_no_bytes() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(writer);
    let result = super::registry::model_bytes(fs::File::from(OwnedFd::from(reader)));
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[path = "../tests/links/deadline.rs"]
mod deadline;

#[test]
fn a_status_lookup_failure_preserves_the_os_error() {
    use super::anchor::{Opened, opened};

    let scratch = Scratch::new("links-unsearchable-parent");
    let dir = scratch.0.join("locked");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("cited.txt");
    std::io::Write::write_all(&mut fs::File::create_new(&path).unwrap(), b"one\n").unwrap();
    let original = fs::metadata(&dir).unwrap().permissions();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o600)).unwrap();
    let lookup = fs::symlink_metadata(&path);
    let mut reached_open = false;
    let result = opened(&path, &mut || false, &mut |_, _| reached_open = true);
    fs::set_permissions(&dir, original).unwrap();
    let Err(error) = lookup else {
        eprintln!("search permission is not enforced for this process");
        return;
    };
    assert_eq!(error.raw_os_error(), Some(libc::EACCES));
    assert_eq!(result, Opened::Failed(error.to_string()));
    assert!(!reached_open);
    assert_eq!(
        opened(
            &dir.join("missing.txt"),
            &mut || false,
            &mut |_, _| unreachable!()
        ),
        Opened::NoFile
    );
}

fn cited_text(label: &str) -> (Scratch, std::path::PathBuf) {
    let scratch = Scratch::new(label);
    let path = scratch.0.join("cited.txt");
    fs::write(&path, "one\n").expect("the cited file is written");
    (scratch, path)
}

/// A `..` after `docs/loop` cannot bypass the loop: the walk must resolve `docs/loop` before it can
/// visit the parent.
#[test]
fn the_anchor_resolve_refuses_a_walk_that_stops_at_a_looping_link() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("links-resolve");
    let root = scratch.0.join("root");
    fs::create_dir_all(root.join("docs")).expect("the tree is made");
    fs::write(scratch.0.join("outside.txt"), "one\n").expect("the outside file is written");
    fs::write(root.join("docs/in.txt"), "one\n").expect("the inside file is written");
    symlink("loop", root.join("docs/loop")).expect("the loop is made");
    symlink(scratch.0.join("outside.txt"), root.join("docs/out.txt")).expect("the link is made");
    symlink("loop/../out.txt", root.join("docs/via-out.txt")).expect("the link is made");
    symlink("loop/../in.txt", root.join("docs/via-in.txt")).expect("the link is made");
    symlink("in.txt", root.join("docs/direct.txt")).expect("the link is made");
    let inside = Some(root.join("docs/in.txt"));
    let rows = [
        ("docs/via-out.txt", false, None),
        ("docs/via-in.txt", false, None),
        ("docs/out.txt", true, None),
        ("docs/direct.txt", true, inside.clone()),
        ("docs/in.txt", true, inside),
    ];
    for (cited, whole, resolved) in rows {
        let walked = crate::paths::walks_whole(root.join(cited).as_os_str().as_bytes());
        assert_eq!(walked.expect("the path is walked"), whole, "{cited}");
        let found = super::anchor::resolved_under(&root, &Text::from(cited)).unwrap();
        assert_eq!(found, resolved, "{cited}");
    }
}

/// `opened` finds a regular file at the name ahead of its open, and a writerless FIFO takes the
/// name behind that test. The open returns for the FIFO, the test of the opened file finds no
/// regular file, and `opened` returns before the deadline. In the control, `opened` returns the
/// original file's text.
#[test]
fn a_fifo_that_takes_the_name_of_a_text_file_ahead_of_its_open_is_no_file() {
    use super::anchor::{Opened, Step, opened};
    for swapped in [true, false] {
        let (scratch, path) = cited_text("links-swap");
        let fifo = scratch.0.join("fifo");
        mkfifo(&fifo);
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if swapped && step == Step::Named {
                fs::rename(&fifo, &path).expect("the FIFO takes the name");
            }
        };
        let (read, released) = deadline::within(&path, || opened(&path, &mut || false, &mut swap));
        assert!(
            !released,
            "{swapped}: the open returns with no writer opened on the FIFO, which {:?} allow",
            deadline::DEADLINE
        );
        let expected = if swapped {
            Opened::NoFile
        } else {
            Opened::Bytes(b"one\n".to_vec())
        };
        assert_eq!(read, expected, "{swapped}");
    }
}

fn text_of(path: &std::path::Path) -> super::anchor::Opened {
    super::anchor::opened(path, &mut || false, &mut |_, _| {})
}

/// A fresh `opened` call confirms that the path resolves to the replacement, so the original text
/// distinguishes a read from the open file from a second lookup by name.
#[test]
fn the_read_is_of_the_tested_file_whatever_takes_its_name() {
    use super::anchor::{Opened, Step, opened};
    for (taken_by_fifo, at) in [
        (true, Step::Opened),
        (false, Step::Opened),
        (true, Step::Tested),
        (false, Step::Tested),
    ] {
        let arm = format!("FIFO {taken_by_fifo}, at {at:?}");
        let (scratch, path) = cited_text("links-pin");
        let other = scratch.0.join("other");
        if taken_by_fifo {
            mkfifo(&other);
        } else {
            fs::write(&other, "two\n").expect("the second file is written");
        }
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == at {
                fs::rename(&other, &path).expect("the other entry takes the name");
            }
        };
        let (read, released) = deadline::within(&path, || opened(&path, &mut || false, &mut swap));
        assert!(!released, "{arm}: the read opens no FIFO");
        assert_eq!(read, Opened::Bytes(b"one\n".to_vec()), "{arm}");
        let (anew, released) = deadline::within(&path, || text_of(&path));
        assert!(!released, "{arm}: the new open waits on no FIFO");
        let named = if taken_by_fifo {
            Opened::NoFile
        } else {
            Opened::Bytes(b"two\n".to_vec())
        };
        assert_eq!(anew, named, "{arm}");
    }
}

/// The regular-file control isolates the symlink as the cause of `Opened::NoFile`.
#[test]
fn a_link_that_takes_the_name_of_a_text_file_ahead_of_its_open_is_no_file() {
    use super::anchor::{Opened, Step, opened};
    for linked in [true, false] {
        let (scratch, path) = cited_text("links-swapped-link");
        let away = Scratch::new("links-swapped-link-outside");
        let outside = away.0.join("outside.txt");
        fs::write(&outside, "two\n").expect("the outside file is written");
        let other = scratch.0.join("other");
        if linked {
            std::os::unix::fs::symlink(&outside, &other).expect("the link is made");
        } else {
            fs::write(&other, "two\n").expect("the second file is written");
        }
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == Step::Named {
                fs::rename(&other, &path).expect("the other entry takes the name");
            }
        };
        let read = opened(&path, &mut || false, &mut swap);
        let expected = if linked {
            Opened::NoFile
        } else {
            Opened::Bytes(b"two\n".to_vec())
        };
        assert_eq!(read, expected, "{linked}");
        assert_eq!(text_of(&outside), Opened::Bytes(b"two\n".to_vec()));
    }
}

/// Reading each target directly confirms that the symlink accounts for `Opened::NoFile`.
#[test]
fn a_link_at_the_name_of_a_text_file_is_no_file() {
    use super::anchor::Opened;
    let (scratch, target) = cited_text("links-final-link");
    let (away, outside) = cited_text("links-final-link-outside");
    for (name, to) in [("beside.txt", &target), ("away.txt", &outside)] {
        let link = scratch.0.join(name);
        std::os::unix::fs::symlink(to, &link).expect("the link is made");
        assert!(link.is_file(), "{name}: the link names a regular file");
        assert_eq!(text_of(&link), Opened::NoFile, "{name}");
        assert_eq!(text_of(to), Opened::Bytes(b"one\n".to_vec()), "{name}");
    }
    drop(away);
}

/// The value of `F_SETSIG` in Linux's `fcntl.h`.
const F_SETSIG: libc::c_int = 10;

/// [`Lease::over`] retries `F_SETLEASE` on `EAGAIN` until this timeout expires.
const LEASE_WAIT: Duration = Duration::from_secs(2);

/// The [`Lease`] watchdog requests an unlock if its wait on `ended` times out after `LEASE_RESCUE`.
const LEASE_RESCUE: Duration = Duration::from_secs(20);

/// `Lease` owns the descriptor that holds the process's write lease. The kernel signals a lease break
/// with `SIGURG`, which the process ignores by default. The watchdog requests an unlock if its wait on
/// `ended` times out after [`LEASE_RESCUE`]. If the watchdog times out, `Lease::drop` panics unless
/// the dropping thread is already panicking. Dropping `Lease` ends the watchdog and closes the
/// descriptor.
struct Lease {
    file: std::sync::Arc<fs::File>,
    done: Option<std::sync::mpsc::Sender<()>>,
    watchdog: Option<std::thread::JoinHandle<bool>>,
}

impl Lease {
    /// `take` creates `path` with `text` and takes the lease through that same open file description,
    /// so a child forked by another test thread shares the leased open file description.
    /// `take` is `None` where `F_SETLEASE` fails with `EINVAL`, or still answers `EAGAIN` after
    /// [`LEASE_WAIT`] for a file on NFS or SMB.
    ///
    /// # Panics
    ///
    /// `take` panics if the create, the write or `F_SETSIG` fails, `F_SETLEASE` fails with another
    /// error, or `F_SETLEASE` still answers `EAGAIN` after [`LEASE_WAIT`] on another file system.
    fn take(path: &std::path::Path, text: &str) -> Option<Self> {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)
            .expect("the leased file is created");
        Self::over(file, text, path)
    }

    /// `unnamed` creates a file that no directory entry names, on the file system of the directory
    /// `dir`, writes `text` to it and takes the lease through that same open file description.
    /// [`Lease::name`] gives the file its first directory entry. `unnamed` is `None` where
    /// [`Lease::take`] is, and where the open with `O_TMPFILE` fails with `EOPNOTSUPP`, the error of
    /// a file system without unnamed files, or with `EISDIR`, the error of a kernel without
    /// `O_TMPFILE`.
    ///
    /// # Panics
    ///
    /// `unnamed` panics if the open fails with another error, and where [`Lease::take`] panics
    /// after its create.
    fn unnamed(dir: &std::path::Path, text: &str) -> Option<Self> {
        let file = match Disk.open_unnamed(dir) {
            Ok(file) => file,
            Err(error) if matches!(error.raw_os_error(), Some(libc::EOPNOTSUPP | libc::EISDIR)) => {
                return None;
            }
            Err(error) => panic!("{}: O_TMPFILE: {error}", dir.display()),
        };
        Self::over(file, text, dir)
    }

    /// `over` writes `text` to `file` and takes the write lease through its open file description.
    /// The `F_SETLEASE` panic message includes `shown`.
    fn over(mut file: fs::File, text: &str, shown: &std::path::Path) -> Option<Self> {
        std::io::Write::write_all(&mut file, text.as_bytes()).expect("the leased file is written");
        // SAFETY: `file` keeps the descriptor open, and `F_SETSIG` takes an integer argument.
        let set = unsafe { libc::fcntl(file.as_raw_fd(), F_SETSIG, libc::SIGURG as libc::c_ulong) };
        assert_eq!(set, 0, "F_SETSIG: {}", std::io::Error::last_os_error());
        let begun = Instant::now();
        loop {
            // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer argument.
            if unsafe {
                libc::fcntl(
                    file.as_raw_fd(),
                    libc::F_SETLEASE,
                    libc::F_WRLCK as libc::c_ulong,
                )
            } == 0
            {
                break;
            }
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINVAL) => return None,
                Some(libc::EAGAIN) if begun.elapsed() < LEASE_WAIT => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Some(libc::EAGAIN) if on_a_network_file_system(&file) => return None,
                _ => panic!("{}: F_SETLEASE: {error}", shown.display()),
            }
        }
        let file = std::sync::Arc::new(file);
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let held = std::sync::Arc::clone(&file);
        let watchdog = std::thread::spawn(move || {
            let late =
                ended.recv_timeout(LEASE_RESCUE) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
            if late {
                // SAFETY: `held` keeps the descriptor open, and the command takes an integer argument.
                unsafe {
                    libc::fcntl(
                        held.as_raw_fd(),
                        libc::F_SETLEASE,
                        libc::F_UNLCK as libc::c_ulong,
                    )
                };
            }
            late
        });
        Some(Self {
            file,
            done: Some(done),
            watchdog: Some(watchdog),
        })
    }

    /// # Panics
    ///
    /// `breaking` panics if `F_GETLEASE` fails.
    fn breaking(&self) -> bool {
        // SAFETY: `self.file` holds the descriptor open through the call.
        let held =
            unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE, 0 as libc::c_ulong) };
        assert!(held >= 0, "F_GETLEASE: {}", std::io::Error::last_os_error());
        held != libc::F_WRLCK
    }

    /// `name` links the leased file as `name` in the open `directory`, which lies on the file's own
    /// file system. Linking preserves the write lease; opening or truncating the file triggers a
    /// lease break.
    fn name(&self, directory: &fs::File, name: &str) {
        Disk.link(&self.file, directory, OsStr::new(name))
            .expect("the leased file is linked");
    }

    fn names(&self) -> u64 {
        use std::os::unix::fs::MetadataExt;
        let status = self
            .file
            .metadata()
            .expect("the leased file's status reads");
        status.nlink()
    }

    fn give_up(&self) {
        // SAFETY: the value keeps the descriptor open, and the command takes an integer argument.
        let removed = unsafe {
            libc::fcntl(
                self.file.as_raw_fd(),
                libc::F_SETLEASE,
                libc::F_UNLCK as libc::c_ulong,
            )
        };
        assert_eq!(
            removed,
            0,
            "F_SETLEASE: {}",
            std::io::Error::last_os_error()
        );
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.done.take());
        let late = self
            .watchdog
            .take()
            .is_some_and(|watchdog| watchdog.join().unwrap_or(false));
        if late && !std::thread::panicking() {
            panic!("the write lease stood for {LEASE_RESCUE:?}, and its watchdog removed it");
        }
    }
}

fn leased(label: &str) -> Option<(Scratch, std::path::PathBuf, Lease)> {
    let scratch = Scratch::new(label);
    let path = scratch.0.join("cited.txt");
    let Some(lease) = Lease::take(&path, "one\n") else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return None;
    };
    Some((scratch, path, lease))
}

/// A descriptor of this process holds a write lease on the cited file. The first open begins the
/// lease break and fails with `EWOULDBLOCK`. The probe checks `lease.breaking()` before releasing the
/// lease to verify that the open triggered the break.
#[test]
fn a_text_file_under_a_write_lease_is_read_once_the_lease_breaks() {
    use super::anchor::{Opened, opened};
    let Some((_scratch, path, lease)) = leased("links-lease") else {
        return;
    };
    let mut broken = Vec::new();
    let mut probe = || {
        broken.push(lease.breaking());
        lease.give_up();
        false
    };
    let read = opened(&path, &mut probe, &mut |_, _| {});
    assert_eq!(read, Opened::Bytes(b"one\n".to_vec()));
    assert_eq!(
        broken,
        [true],
        "the probe is asked once, under the broken lease"
    );
}

#[test]
fn a_write_lease_that_stands_across_two_retries_is_waited_out() {
    use super::anchor::{Opened, Step, opened};
    let Some((_scratch, path, lease)) = leased("links-lease-held") else {
        return;
    };
    let opens = std::cell::Cell::new(0_usize);
    let mut broken = Vec::new();
    let mut probe = || {
        broken.push((opens.get(), lease.breaking()));
        if broken.len() == 3 {
            lease.give_up();
        }
        false
    };
    let mut count = |step: Step, _: Option<&fs::File>| {
        if step == Step::Named {
            opens.set(opens.get() + 1);
        }
    };
    let read = opened(&path, &mut probe, &mut count);
    assert_eq!(read, Opened::Bytes(b"one\n".to_vec()));
    assert_eq!(
        broken,
        [(1, true), (2, true), (3, true)],
        "each ask follows an open of its own under the breaking lease"
    );
    assert_eq!(opens.get(), 4, "the fourth open reads the file");
}

#[test]
fn a_probe_that_says_stop_under_a_write_lease_ends_the_wait() {
    use super::anchor::{Opened, opened};
    let Some((_scratch, path, lease)) = leased("links-lease-stop") else {
        return;
    };
    let read = opened(&path, &mut || true, &mut |_, _| {});
    assert!(lease.breaking(), "the open breaks the lease");
    assert_eq!(read, Opened::Stopped);
}

const ABSTRACTED: &str = r#"{"models": [{"path": "tla/Lifecycle.tla", "kinds": ["action"]}], "rows": [{"model": "tla/Lifecycle.tla", "kind": "action", "name": "A", "note": "n", "abstraction": "a"}]}"#;

/// Writes the entry of the one action `A == TRUE` beside the registry under `root`, with the digest `words` of its row.
/// `digest` is that of the lines `A`, `==` and `TRUE` with an empty one behind them.
fn recorded(root: &std::path::Path, words: &str) {
    let digest = "a15630bc2e0cb995c72aca9700cb443ee9c65030486b43b98dc78da5c3a5f1b4";
    let entry = format!(r#"{{"digest": "{digest}", "words": "{words}"}}"#);
    let entries = format!(r#"{{"tla/Lifecycle.tla": {{"A": {entry}}}}}"#);
    fs::write(root.join("verification/models/definitions.json"), entries).expect("written");
}

/// The SHA-256 of the row of [`ABSTRACTED`] as `json.dumps(row, sort_keys=True)` writes it.
const ABSTRACTED_WORDS: &str = "5f7f1c80c09b51a72d0a305b43dae91d71c94aabb23680beaa8be319d48736b9";
/// The same of the row of [`CITING`].
const CITING_WORDS: &str = "22c6e4d14d0b098d9ef72cd71f9cb4a29d66e07b83fa22e5c1eed855a6d323b9";

/// The registry's open fails with `EWOULDBLOCK` under a write lease, and the check asks its probe
/// before each retry for up to one second. If the probe releases the lease on its first call, the
/// check returns `Outcome::Refused(Vec::new())`. If the probe returns `true`, the check returns
/// `Outcome::Stopped`. If the lease stands, the check returns `Outcome::Ended` with the open's
/// error after one second.
#[test]
fn a_registry_under_a_write_lease_is_opened_again_for_one_second() {
    for arm in ["given up", "stopped", "held"] {
        let scratch = Scratch::new("links-lease-registry");
        let root = scratch.0.join("root");
        fs::create_dir(&root).expect("the root is made");
        let root = fs::canonicalize(root).expect("the root resolves");
        for dir in ["verification/models", "tla"] {
            fs::create_dir_all(root.join(dir)).expect("a directory of the tree is made");
        }
        fs::write(
            root.join("tla/Lifecycle.tla"),
            "---- MODULE Lifecycle ----\nA == TRUE\nNext == A\n====\n",
        )
        .expect("written");
        recorded(&root, ABSTRACTED_WORDS);
        let registry = root.join("verification/models/links.json");
        let Some(lease) = Lease::take(&registry, ABSTRACTED) else {
            eprintln!("the filesystem refuses a write lease, so the property is not exercised");
            return;
        };
        let mut asks = 0_usize;
        let mut stop = || {
            if asks == 0 {
                assert!(
                    lease.breaking(),
                    "{arm}: the registry's open breaks the lease"
                );
            }
            asks += 1;
            if arm == "given up" && asks == 1 {
                lease.give_up();
            }
            arm == "stopped"
        };
        let case = crate::tla_check::Case::new("lease", "M.cfg", "M.tla", "Lifecycle.tla", &["A"]);
        let begun = Instant::now();
        let outcome = super::check(&root, &[case], &mut stop);
        let waited = begun.elapsed();
        match arm {
            "given up" => {
                assert_eq!(outcome, super::Outcome::Refused(Vec::new()), "{arm}");
                assert_eq!(
                    asks, 5,
                    "one ask under the lease, one after the registry's read and three ahead of \
                     the model's steps"
                );
            }
            "stopped" => {
                assert_eq!(outcome, super::Outcome::Stopped, "{arm}");
                assert_eq!(asks, 1, "{arm}");
            }
            _ => {
                assert_eq!(
                    outcome,
                    super::Outcome::Ended(Text::from(
                        "unreadable verification/models/links.json: Resource temporarily \
                         unavailable (os error 11)"
                    )),
                    "{arm}"
                );
                assert!(asks > 1, "{arm}: {asks} asks");
                assert!(
                    (Duration::from_secs(1)..LEASE_RESCUE).contains(&waited),
                    "{arm}: the check ended after {waited:?}"
                );
            }
        }
    }
}

/// A registry whose one row cites the text file `docs/cited.txt`, which the check reads itself.
const CITING: &str = r#"{"models": [{"path": "tla/Lifecycle.tla", "kinds": ["action"]}], "rows": [{"model": "tla/Lifecycle.tla", "kind": "action", "name": "A", "note": "n", "anchors": [{"path": "docs/cited.txt", "quote": "one"}]}]}"#;

/// The probe answers with the lease's state, so it says stop at the one ask that `check` makes while
/// the cited file's lease is breaking. In the control the probe gives the lease up at that ask and
/// returns `false`; `check` returns `Outcome::Refused(Vec::new())`.
///
/// Where the file system makes an unnamed file, the probe asserts a zero link count at each of the
/// first four readings and links the cited file into the tree after the fourth, at the last ask
/// before `check` opens the file. Those readings therefore hold whatever another process opens by
/// a name of the tree. From the link on, whichever conflicting open comes first begins the lease
/// break, and the check's open fails with `EWOULDBLOCK` in either order. With `ahead`, the probe
/// attempts a conflicting open before `check` through a second open file description, and the
/// readings and both outcomes are the same.
///
/// The last reading is `true` from the first conflicting open, whichever process makes it. A run
/// shows that the last ask follows the check's own failed open only where that open is the first:
/// in the arms without `ahead`, with no open of the linked file by another process.
///
/// Where the file system makes no unnamed file, the cited file has its name from the start, and an
/// open by another process before the fourth reading fails the case.
#[test]
fn a_probe_that_says_stop_under_a_write_lease_stops_the_check() {
    const READINGS: [bool; 5] = [false, false, false, false, true];
    for (stopping, ahead) in [(true, false), (false, false), (true, true), (false, true)] {
        let scratch = Scratch::new("links-lease-check");
        let root = scratch.0.join("root");
        fs::create_dir(&root).expect("the root is made");
        let root = fs::canonicalize(root).expect("the root resolves");
        for dir in ["verification/models", "tla", "docs"] {
            fs::create_dir_all(root.join(dir)).expect("a directory of the tree is made");
        }
        fs::write(root.join("verification/models/links.json"), CITING).expect("written");
        recorded(&root, CITING_WORDS);
        fs::write(
            root.join("tla/Lifecycle.tla"),
            "---- MODULE Lifecycle ----\nA == TRUE\nNext == A\n====\n",
        )
        .expect("written");
        let cited = root.join("docs/cited.txt");
        let docs = fs::File::open(root.join("docs")).expect("the cited file's directory opens");
        let unnamed = Lease::unnamed(&root.join("docs"), "one\n");
        let links_late = unnamed.is_some();
        let Some(lease) = unnamed.or_else(|| Lease::take(&cited, "one\n")) else {
            eprintln!("the filesystem refuses a write lease, so the property is not exercised");
            return;
        };
        if !links_late {
            eprintln!(
                "the filesystem makes no unnamed file, so the cited file has its name from the start"
            );
        }
        let mut asked = Vec::new();
        let mut stop = || {
            let breaking = lease.breaking();
            asked.push(breaking);
            if links_late && asked.len() < READINGS.len() {
                assert_eq!(
                    lease.names(),
                    0,
                    "ask {}: the cited file has no name",
                    asked.len()
                );
            }
            if asked.len() == READINGS.len() - 1 {
                if links_late {
                    lease.name(&docs, "cited.txt");
                }
                if ahead {
                    let first = fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&cited);
                    assert_eq!(
                        first.map(drop).map_err(|error| error.raw_os_error()),
                        Err(Some(libc::EWOULDBLOCK)),
                        "an open ahead of the check's own finds the lease"
                    );
                }
            }
            if breaking && !stopping {
                lease.give_up();
            }
            breaking && stopping
        };
        let case = crate::tla_check::Case::new("lease", "M.cfg", "M.tla", "Lifecycle.tla", &["A"]);
        let outcome = super::check(&root, &[case], &mut stop);
        let expected = if stopping {
            super::Outcome::Stopped
        } else {
            super::Outcome::Refused(Vec::new())
        };
        assert_eq!(
            outcome, expected,
            "{stopping} {ahead}: the probe read {asked:?}"
        );
        assert_eq!(
            asked, READINGS,
            "{stopping} {ahead}: one ask after the registry's read, three ahead of the model's \
             steps, and one under the breaking lease"
        );
    }
}

/// A writerless FIFO takes the name at the probe's first call, while the lease is held. The name
/// test ahead of the next open finds the FIFO, and `opened` returns `Opened::NoFile` before the
/// deadline.
#[test]
fn a_fifo_that_takes_the_name_of_a_leased_text_file_is_no_file() {
    use super::anchor::{Opened, opened};
    let Some((scratch, path, lease)) = leased("links-lease-fifo") else {
        return;
    };
    let fifo = scratch.0.join("fifo");
    mkfifo(&fifo);
    let mut broken = Vec::new();
    let mut probe = || {
        if broken.is_empty() {
            fs::rename(&fifo, &path).expect("the FIFO takes the name");
        }
        broken.push(lease.breaking());
        false
    };
    let (read, released) = deadline::within(&path, || opened(&path, &mut probe, &mut |_, _| {}));
    assert!(!released, "no open waits on the FIFO");
    assert_eq!(read, Opened::NoFile);
    assert_eq!(
        broken,
        [true],
        "the probe is asked once, under the broken lease"
    );
}

/// The caller must keep the thread identified by `id` alive while `waits_in` reads its
/// `/proc/self/task/{id}` records. `waits_in` holds where the thread sleeps and both reads of its
/// system call, one before the `stat` read and one after, each yield a syscall number in `calls`.
///
/// # Panics
///
/// `waits_in` panics at the first read of a record that fails.
fn waits_in(id: libc::pid_t, calls: &[libc::c_long]) -> bool {
    let [before, stat, after] = ["syscall", "stat", "syscall"].map(|record| {
        let path = format!("/proc/self/task/{id}/{record}");
        fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "the thread's wait is read from /proc/self/task/{id}/syscall and \
                 /proc/self/task/{id}/stat, and {path} cannot be read: {error}"
            )
        })
    });
    let waiting = |call: &str| {
        let number = call.split_whitespace().next().and_then(|n| n.parse().ok());
        number.is_some_and(|number| calls.contains(&number))
    };
    let asleep = stat
        .rsplit_once(") ")
        .is_some_and(|(_, state)| state.starts_with('S'));
    waiting(&before) && asleep && waiting(&after)
}

/// A thread waits in its blocking open of a FIFO for writing, and any open of that FIFO for
/// reading wakes it. With the FIFO at the cited name, `opened` returns `Opened::NoFile` and the
/// writer still waits. In the control the FIFO takes the name behind the name test, the reading
/// open of `opened` wakes the writer, and `opened` returns `Opened::NoFile` from the test of the
/// opened file. After `openat` returns, the writer waits on `stays` so the test can still read the
/// thread's records. The writer calls `openat` once, so observing `SYS_openat` both before and
/// after the `stat` read places the sampled state within that call.
#[test]
fn a_fifo_at_the_name_of_a_text_file_gets_no_reading_open() {
    use super::anchor::{Opened, Step, opened};
    use std::os::fd::FromRawFd;
    for at_the_name in [true, false] {
        let (scratch, path) = cited_text("links-fifo-unopened");
        let fifo = scratch.0.join("fifo");
        mkfifo(&fifo);
        let (named, name) = std::sync::mpsc::channel();
        let (read_out, stays) = std::sync::mpsc::channel::<()>();
        let to_open = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
        let writer = std::thread::spawn(move || {
            // SAFETY: `sigfillset` initializes the signal set before `pthread_sigmask` reads
            // it, and `to_open` is a NUL-terminated path that outlives `openat`.
            let opened = unsafe {
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&mut all);
                libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut());
                let _ = named.send(libc::gettid());
                let flags = libc::O_WRONLY | libc::O_CLOEXEC;
                libc::openat(libc::AT_FDCWD, to_open.as_ptr(), flags)
            };
            assert!(opened >= 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `openat` gives the caller sole ownership of `opened`.
            drop(unsafe { OwnedFd::from_raw_fd(opened) });
            let _ = stays.recv();
        });
        let id = name.recv().expect("the writer names its thread");
        let begun = Instant::now();
        while !waits_in(id, &[libc::SYS_openat]) {
            let waited = begun.elapsed() < std::time::Duration::from_secs(60);
            assert!(waited, "{at_the_name}: the writer reaches its open");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut taken = false;
        let mut swap = |step: Step, _: Option<&fs::File>| {
            if step == Step::Named {
                fs::rename(&fifo, &path).expect("the FIFO takes the name");
                taken = true;
            }
        };
        if at_the_name {
            swap(Step::Named, None);
        }
        let read = opened(&path, &mut || false, &mut swap);
        let waiting = waits_in(id, &[libc::SYS_openat]);
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(if taken { &path } else { &fifo })
            .expect("the FIFO opens for reading");
        drop(read_out);
        writer.join().expect("the writer's open returns");
        drop(reader);
        assert_eq!(read, Opened::NoFile, "{at_the_name}");
        assert_eq!(waiting, at_the_name, "{at_the_name}: the writer waits");
        assert!(taken, "{at_the_name}: the FIFO took the name");
    }
}

/// `opened` clears `O_NONBLOCK` ahead of the read. In the control, a descriptor that the case
/// opens with `OPEN_FLAGS` holds the flag.
#[test]
fn the_read_of_a_text_file_is_a_blocking_one() {
    use super::anchor::{OPEN_FLAGS, Opened, Step, opened};
    let (_scratch, path) = cited_text("links-blocking-read");
    let nonblocking = |file: &fs::File| {
        // SAFETY: `file` keeps the descriptor open, and `F_GETFL` touches no memory of the caller.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL, 0 as libc::c_ulong) };
        assert!(flags >= 0, "{}", std::io::Error::last_os_error());
        flags & libc::O_NONBLOCK != 0
    };
    let mut at_the_read = None;
    let mut see = |step: Step, file: Option<&fs::File>| {
        if step == Step::Tested {
            at_the_read = file.map(nonblocking);
        }
    };
    let read = opened(&path, &mut || false, &mut see);
    assert_eq!(read, Opened::Bytes(b"one\n".to_vec()));
    assert_eq!(at_the_read, Some(false), "the flag is clear at the read");
    let control = fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_FLAGS)
        .open(&path)
        .expect("the cited file opens");
    assert!(nonblocking(&control), "the open sets the flag");
}
