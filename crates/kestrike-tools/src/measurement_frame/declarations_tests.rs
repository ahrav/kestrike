use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{
    PROGRAM, admitted, located, physical, placed, python_declarations, runnable, searched,
};
use crate::environ::{Environ, first_of_each, remove, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::Value;
use crate::measurement_frame::Sources;
use crate::measurement_frame::sources_support;
use crate::measurement_frame::tracked_tree::environ;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

fn standing(body: &str) -> (Scratch, PathBuf, Sources) {
    let scratch = Scratch::new("declarations");
    let python = scratch.0.join("python");
    script(&python, body);
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), environ())
        .with_python(python.clone().into());
    (scratch, python, sources)
}

fn fault(found: Result<BTreeSet<Text>, Refusal>) -> String {
    let refusal = found.expect_err("the reply is a fault");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal:?}");
    refusal.sentence().to_string()
}

fn named(python: &Path) -> String {
    format!("`{}`", python.display())
}

/// A stand-in's script holds `path` between apostrophes, which an apostrophe inside `path` would end.
fn quoted(path: &Path) -> &str {
    let shown = path.to_str().expect("a scratch path is UTF-8");
    assert!(!shown.contains('\''), "{shown} is quoted whole");
    shown
}

fn listed(entries: &[&Path]) -> OsString {
    std::env::join_paths(entries).expect("no entry of the PATH holds a colon")
}

fn recording(ran: &Path) -> String {
    format!(
        "#!/bin/sh\nprintf '%s' \"$0\" > '{}'\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n",
        quoted(ran)
    )
}

fn started_by(ran: &Path) -> Text {
    let path = fs::read(ran).expect("the stand-in wrote its path");
    fs::remove_file(ran).expect("the record is removed");
    Text::from_os(&OsString::from_vec(path))
}

fn shown(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

/// A relative spelling of the absolute `path` from the directory the test process runs in.
fn climbing(path: &Path) -> PathBuf {
    let here = std::env::current_dir().expect("the test process has a directory");
    let mut relative: PathBuf = here.components().skip(1).map(|_| "..").collect();
    relative.push(path.strip_prefix("/").expect("a scratch path is absolute"));
    relative
}

#[test]
fn a_reply_of_declared_with_no_line_is_the_empty_set() {
    let (_scratch, _python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n");
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    let (_scratch, _python, sources) = standing(
        "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\ndef a\\nclass B\\ndef a\\ndef _\\303\\251t\\303\\2512\\n'\n",
    );
    let found: BTreeSet<Text> = ["def a", "class B", "def _été2"]
        .into_iter()
        .map(Text::from)
        .collect();
    assert_eq!(python_declarations(&sources, "def a(): pass\n"), Ok(found));
}

#[test]
fn a_reply_of_refused_is_the_parser_s_message() {
    let (_scratch, _python, sources) = standing(
        "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'refused\\ninvalid syntax (<unknown>, line 1)\\n'\n",
    );
    let refusal = python_declarations(&sources, "def (\n").expect_err("the source is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence().to_string(),
        "does not parse as Python: invalid syntax (<unknown>, line 1)"
    );
    let (_scratch, _python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'refused\\nfirst\\nsecond\\n\\n'\n");
    let refusal = python_declarations(&sources, "def (\n").expect_err("the source is refused");
    assert_eq!(
        refusal.sentence().to_string(),
        "does not parse as Python: first\nsecond\n"
    );
}

#[test]
fn a_reply_without_its_final_line_feed_is_a_fault() {
    for reply in [
        "",
        "declared",
        "declared\\ndef a",
        "refused\\ninvalid syntax",
    ] {
        let (_scratch, python, sources) = standing(&format!(
            "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf '{reply}'\n"
        ));
        assert_eq!(
            fault(python_declarations(&sources, "def a(): pass\n")),
            format!("{} replied with no final line feed", named(&python)),
            "{reply}"
        );
    }
}

#[test]
fn a_reply_whose_body_breaks_its_form_is_a_fault() {
    for (reply, tail) in [
        ("refused\\n", "replied refused with no message".to_owned()),
        (
            "declared\\n\\n",
            "replied the row '', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\nfooter\\n",
            "replied the row 'footer', which names no def or class".to_owned(),
        ),
        (
            "declared\\nfn ghost\\n",
            "replied the row 'fn ghost', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef \\n",
            "replied the row 'def ', which names no def or class".to_owned(),
        ),
        (
            "declared\\nclass a b\\n",
            "replied the row 'class a b', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\ndef 9a\\n",
            "replied the row 'def 9a', which names no def or class".to_owned(),
        ),
        (
            "declared\\nclass 9a\\n",
            "replied the row 'class 9a', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a-b\\n",
            "replied the row 'def a-b', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\001b\\n",
            "replied the row 'def a\\x01b', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\302\\200b\\n",
            "replied the row 'def a\\x80b', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\302\\240b\\n",
            "replied the row 'def a\\xa0b', which names no def or class".to_owned(),
        ),
        (
            "declared\\ndef a\\342\\200\\250b\\n",
            "replied the row 'def a\\u2028b', which names no def or class".to_owned(),
        ),
    ] {
        let (_scratch, python, sources) = standing(&format!(
            "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf '{reply}'\n"
        ));
        assert_eq!(
            fault(python_declarations(&sources, "def a(): pass\n")),
            format!("{} {tail}", named(&python)),
            "{reply}"
        );
    }
    let (_scratch, _python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'refused\\n\\n'\n");
    let refusal = python_declarations(&sources, "def (\n").expect_err("the source is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(refusal.sentence().to_string(), "does not parse as Python: ");
}

#[test]
fn a_bare_command_with_no_path_in_the_environment_does_not_start() {
    let scratch = Scratch::new("declarations");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory of the stand-in is made");
    let ran = scratch.0.join("ran");
    script(
        &bin.join("python3"),
        &format!(
            "#!/bin/sh\n: > '{}'\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n",
            quoted(&ran)
        ),
    );
    let mut given = environ();
    remove(&mut given, "PATH");
    let absent = scratch.0.join("absent");
    let sources = Sources::new(scratch.0.clone(), absent, given.clone());
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        "`python3` did not run: a command named without a slash needs a PATH in the environment"
    );
    set(&mut given, "PATH", listed(&[&bin]));
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given);
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    assert!(ran.is_file(), "the stand-in on the given PATH started");
}

#[test]
fn a_bare_command_starts_by_the_path_of_the_first_executable_file_of_its_name_on_path() {
    let scratch = Scratch::new("declarations");
    let made = |name: &str| {
        let made = scratch.0.join(name);
        fs::create_dir(&made).expect("a directory of the case is made");
        made
    };
    let (build, folder, plain, broken, held) = (
        made("build"),
        made("folder"),
        made("plain"),
        made("broken"),
        made("held"),
    );
    fs::create_dir(folder.join("python3")).expect("a directory takes the name");
    fs::write(plain.join("python3"), "#!/bin/sh\nexit 9\n").expect("a plain file is written");
    let unmade = Path::new("/kestrike-unmade/interpreter");
    script(&broken.join("python3"), &format!("#!{}\n", quoted(unmade)));
    let ran = scratch.0.join("ran");
    script(
        &held.join("python3"),
        &format!(
            "#!/bin/sh\nprintf '%s' \"$0\" > '{}'\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n",
            quoted(&ran)
        ),
    );
    fs::create_dir(build.join("relative")).expect("a relative entry's directory is made");
    script(&build.join("relative/python3"), "#!/bin/sh\nexit 9\n");
    let on = |entries: &[&Path]| {
        let mut given = environ();
        set(&mut given, "PATH", listed(entries));
        Sources::new(scratch.0.clone(), build.clone(), given)
    };
    let sources = on(&[&folder, &plain, &held]);
    assert_eq!(located(&sources), Ok(held.join("python3")));
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    assert_eq!(
        fs::read(&ran).expect("the stand-in wrote its path"),
        held.join("python3").as_os_str().as_bytes(),
        "the child starts by the path its lookup found"
    );
    assert_eq!(
        located(&on(&[Path::new("relative"), &held])),
        Ok(build.join("relative/python3"))
    );
    assert!(
        !unmade.exists(),
        "the case leaves the interpreter of the broken stand-in unmade"
    );
    let sources = on(&[&broken, &held]);
    assert_eq!(located(&sources), Ok(broken.join("python3")));
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        "`python3` did not run: No such file or directory (os error 2)"
    );
    assert_eq!(
        fault(python_declarations(&on(&[&folder, &plain]), "x = 1\n")),
        "`python3` did not run: no directory of the PATH in the environment holds an executable file of that name"
    );
}

#[test]
fn a_relative_build_directory_starts_the_stand_in_by_its_absolute_path() {
    let scratch = Scratch::new("declarations");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory of the stand-in is made");
    let ran = scratch.0.join("ran");
    for directory in [&bin, &scratch.0] {
        script(&directory.join("python3"), &recording(&ran));
    }
    let relative = climbing(&scratch.0);
    assert!(
        relative.is_relative() && relative.join("bin/python3").is_file(),
        "{} names the scratch tree",
        relative.display()
    );
    let on = |build: &Path, entries: &[&Path]| {
        let mut given = environ();
        set(&mut given, "PATH", listed(entries));
        Sources::new(scratch.0.clone(), build.to_path_buf(), given)
    };
    let absent = scratch.0.join("absent");
    let rows: [(&[&Path], &Path); 5] = [
        (&[Path::new("bin")], &bin),
        (&[Path::new("")], &scratch.0),
        (&[Path::new("absent"), Path::new("")], &scratch.0),
        (&[&absent, Path::new("bin")], &bin),
        (&[&bin, Path::new("")], &bin),
    ];
    for build in [relative.as_path(), scratch.0.as_path()] {
        for (entries, directory) in rows {
            let sources = on(build, entries);
            let expected = directory.join("python3");
            let row = format!("{} with the entries {entries:?}", build.display());
            assert_eq!(located(&sources), Ok(expected.clone()), "{row}");
            assert_eq!(
                python_declarations(&sources, "x = 1\n"),
                Ok(BTreeSet::new()),
                "{row}"
            );
            assert_eq!(started_by(&ran), shown(&expected), "{row}");
        }
    }
}

#[test]
fn a_path_without_a_parent_part_is_made_absolute_with_no_file_system_lookup() {
    let here = std::env::current_dir().expect("the test process has a directory");
    assert_eq!(
        placed(Path::new("unmade/bin/python3")),
        Ok(here.join("unmade/bin/python3"))
    );
    assert_eq!(
        placed(Path::new("/unmade/./bin//python3")),
        Ok(PathBuf::from("/unmade/bin/python3"))
    );
}

#[test]
fn a_bare_command_in_a_linked_directory_starts_by_the_link_s_own_spelling() {
    let scratch = Scratch::new("declarations");
    for made in ["real/bin", "venv"] {
        fs::create_dir_all(scratch.0.join(made)).expect("a directory of the case is made");
    }
    let ran = scratch.0.join("ran");
    script(&scratch.0.join("real/bin/python3"), &recording(&ran));
    let linked = scratch.0.join("venv/bin");
    symlink(scratch.0.join("real/bin"), &linked).expect("the directory's link is made");
    let on = |entry: &Path| {
        let mut given = environ();
        set(&mut given, "PATH", listed(&[entry]));
        Sources::new(scratch.0.clone(), scratch.0.clone(), given)
    };
    let sources = on(&linked);
    assert_eq!(located(&sources), Ok(linked.join("python3")));
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    assert_eq!(
        started_by(&ran),
        shown(&linked.join("python3")),
        "the child starts by the link, where the interpreter looks for its environment"
    );
    let climbing = on(&scratch.0.join("venv/../venv/bin"));
    assert_eq!(
        located(&climbing),
        Ok(scratch.0.join("real/bin/python3")),
        "the same directory spelled with a parent part is resolved"
    );
}

#[test]
fn a_command_with_a_slash_starts_by_an_absolute_path_without_a_parent_part() {
    let scratch = Scratch::new("declarations");
    let real = scratch.0.join("real");
    for made in ["real/build", "real/bin", "bin"] {
        fs::create_dir_all(scratch.0.join(made)).expect("a directory of the case is made");
    }
    let ran = scratch.0.join("ran");
    script(&real.join("bin/python3"), &recording(&ran));
    script(&scratch.0.join("bin/python3"), "#!/bin/sh\nexit 9\n");
    let link = scratch.0.join("link");
    symlink(real.join("build"), &link).expect("the build directory's link is made");
    let on = |build: &Path, python: &Path| {
        Sources::new(scratch.0.clone(), build.to_path_buf(), environ())
            .with_python(python.as_os_str().to_owned())
    };
    let physical = real.join("bin/python3");
    for (build, python) in [
        (scratch.0.as_path(), link.join("../bin/python3")),
        (link.as_path(), PathBuf::from("../bin/python3")),
        (real.as_path(), PathBuf::from("bin/python3")),
        (real.as_path(), PathBuf::from("./bin/python3")),
    ] {
        let sources = on(build, &python);
        let row = format!("{} in {}", python.display(), build.display());
        assert_eq!(located(&sources), Ok(physical.clone()), "{row}");
        assert_eq!(
            python_declarations(&sources, "x = 1\n"),
            Ok(BTreeSet::new()),
            "{row}"
        );
        assert_eq!(started_by(&ran), shown(&physical), "{row}");
    }
    let ending = on(&real, Path::new("bin/.."));
    assert_eq!(
        fault(python_declarations(&ending, "x = 1\n")),
        format!(
            "`bin/..` did not run: the path {} ends in `..` and names no file",
            shown(&real.join("bin/..")).repr()
        )
    );
    let gone = scratch.0.join("absent/../python3");
    assert_eq!(
        fault(python_declarations(&on(&real, &gone), "x = 1\n")),
        format!(
            "{} did not run: the directory {} of the file to start does not resolve: No such file or directory (os error 2)",
            named(&gone),
            shown(&scratch.0.join("absent/..")).repr()
        )
    );
    let venv = scratch.0.join("venv");
    symlink(real.join("bin"), &venv).expect("the directory's link is made");
    let linked = venv.join("python3");
    for python in [linked.clone(), PathBuf::from("venv/python3")] {
        let sources = on(&scratch.0, &python);
        let row = python.display();
        assert_eq!(located(&sources), Ok(linked.clone()), "{row}");
        assert_eq!(
            python_declarations(&sources, "x = 1\n"),
            Ok(BTreeSet::new()),
            "{row}"
        );
        assert_eq!(started_by(&ran), shown(&linked), "{row}");
    }
    for (build, python) in [
        (real.as_path(), "bin/python3/"),
        (real.as_path(), "bin/python3/."),
        (scratch.0.as_path(), "link/../bin/python3/"),
    ] {
        assert_eq!(
            fault(python_declarations(
                &on(build, Path::new(python)),
                "x = 1\n"
            )),
            format!(
                "`{python}` did not run: the path {} ends in `/` or `/.` and names a directory",
                shown(&build.join(python)).repr()
            )
        );
        assert!(!ran.exists(), "{python}: the stand-in did not start");
    }
    let here = std::env::current_dir().expect("the test process has a directory");
    assert_eq!(
        located(&on(Path::new("unmade"), Path::new("bin/python3"))),
        Ok(here.join("unmade/bin/python3")),
        "a relative command under a relative build directory is made absolute"
    );
}

#[test]
fn a_bare_command_found_through_a_link_starts_by_the_physical_path_of_its_directory() {
    let scratch = Scratch::new("declarations");
    let real = scratch.0.join("real");
    for made in ["real/build", "real/bin", "bin", "tool"] {
        fs::create_dir_all(scratch.0.join(made)).expect("a directory of the case is made");
    }
    let ran = scratch.0.join("ran");
    script(&scratch.0.join("tool/standin"), &recording(&ran));
    symlink(scratch.0.join("tool/standin"), real.join("bin/python3"))
        .expect("the interpreter's name is a link");
    script(&scratch.0.join("bin/python3"), "#!/bin/sh\nexit 9\n");
    let link = scratch.0.join("link");
    symlink(real.join("build"), &link).expect("the build directory's link is made");
    let mut given = environ();
    set(&mut given, "PATH", listed(&[Path::new("../bin")]));
    let sources = Sources::new(scratch.0.clone(), link, given);
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    assert_eq!(
        Text::from_os(&OsString::from_vec(
            fs::read(&ran).expect("the stand-in wrote its path")
        )),
        Text::from_os(real.join("bin/python3").as_os_str()),
        "the directory is the physical one and the file's own name stays the link"
    );
    let absent = scratch.0.join("absent");
    assert_eq!(
        physical(&absent, "python3".as_ref()).map_err(|sentence| sentence.to_string()),
        Err(format!(
            "the directory {} of the file to start does not resolve: No such file or directory (os error 2)",
            Text::from_os(absent.as_os_str()).repr()
        ))
    );
}

#[test]
fn a_probe_the_host_refuses_leaves_the_file_the_candidate_and_a_denial_or_a_failed_lookup_skips_it()
{
    let probed = |errno: i32| admitted(Err(io::Error::from_raw_os_error(errno)));
    assert!(admitted(Ok(())));
    for (errno, name) in [(libc::EPERM, "EPERM"), (libc::ENOSYS, "ENOSYS")] {
        assert!(probed(errno), "{name} leaves the permission unknown");
    }
    for (errno, name) in [
        (libc::EACCES, "EACCES"),
        (libc::ENOENT, "ENOENT"),
        (libc::ENOTDIR, "ENOTDIR"),
        (libc::ELOOP, "ELOOP"),
        (libc::ENAMETOOLONG, "ENAMETOOLONG"),
    ] {
        assert!(!probed(errno), "{name} skips the file");
    }
}

fn refusal(errno: i32) -> io::Error {
    io::Error::from_raw_os_error(errno)
}

fn taken(status: io::Result<fs::Metadata>, probe: Option<i32>) -> (bool, bool) {
    let asked = Cell::new(false);
    let taken = runnable(status, || {
        asked.set(true);
        probe.map_or(Ok(()), |errno| Err(refusal(errno)))
    });
    (taken, asked.get())
}

const PROBES: [Option<i32>; 6] = [
    None,
    Some(libc::ENOSYS),
    Some(libc::EPERM),
    Some(libc::EIO),
    Some(libc::EACCES),
    Some(libc::ENOENT),
];

#[test]
fn a_candidate_is_taken_by_its_status_and_its_probe() {
    let scratch = Scratch::new("declarations");
    let file = |mode: u32| {
        let path = scratch.0.join(format!("mode-{mode:o}"));
        fs::write(&path, "").expect("the file is written");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        path
    };
    let passes = |probe: Option<i32>| !matches!(probe, Some(libc::EACCES | libc::ENOENT));
    for mode in [0o755, 0o700, 0o010, 0o001] {
        let path = file(mode);
        for probe in PROBES {
            assert_eq!(
                taken(path.metadata(), probe),
                (passes(probe), true),
                "a regular file of mode {mode:o} under the probe {probe:?}"
            );
        }
    }
    let plain = file(0o644);
    for probe in PROBES {
        assert_eq!(
            taken(plain.metadata(), probe),
            (false, false),
            "a regular file with no execute bit under the probe {probe:?}"
        );
        assert_eq!(
            taken(scratch.0.metadata(), probe),
            (false, false),
            "a directory under the probe {probe:?}"
        );
        for absent in [libc::ENOENT, libc::ENOTDIR, libc::ELOOP, libc::ENAMETOOLONG] {
            assert_eq!(
                taken(Err(refusal(absent)), probe),
                (false, false),
                "a status lookup that fails with {absent} under the probe {probe:?}"
            );
        }
        assert_eq!(
            taken(scratch.0.join("a\0b").metadata(), probe),
            (false, false),
            "a path with a NUL byte under the probe {probe:?}"
        );
        for unread in [libc::EACCES, libc::EPERM, libc::EIO] {
            assert_eq!(
                taken(Err(refusal(unread)), probe),
                (passes(probe), true),
                "a status that cannot be read for {unread} under the probe {probe:?}"
            );
        }
    }
}

#[test]
fn under_a_refused_probe_a_file_that_cannot_run_is_passed_and_the_stand_in_behind_it_starts() {
    let scratch = Scratch::new("declarations");
    let made = |name: &str| {
        let made = scratch.0.join(name);
        fs::create_dir(&made).expect("a directory of the case is made");
        made
    };
    let (folder, plain, held) = (made("folder"), made("plain"), made("held"));
    fs::create_dir(folder.join("python3")).expect("a directory takes the name");
    fs::write(plain.join("python3"), "#!/bin/sh\nexit 9\n").expect("a plain file is written");
    let ran = scratch.0.join("ran");
    script(&held.join("python3"), &recording(&ran));
    let on = |entries: &[&Path]| {
        let mut given = environ();
        set(&mut given, "PATH", listed(entries));
        Sources::new(scratch.0.clone(), scratch.0.clone(), given)
    };
    let none = Err(Text::from(
        "no directory of the PATH in the environment holds an executable file of that name",
    ));
    for errno in [libc::ENOSYS, libc::EPERM] {
        let refused = |_: &Path| Err(refusal(errno));
        let found = searched(&on(&[&folder, &plain, &held]), refused);
        assert_eq!(found, Ok(held.join("python3")), "the probe answers {errno}");
        let started = Sources::new(scratch.0.clone(), scratch.0.clone(), environ())
            .with_python(found.expect("the lookup found a path").into());
        assert_eq!(
            python_declarations(&started, "x = 1\n"),
            Ok(BTreeSet::new())
        );
        assert_eq!(started_by(&ran), shown(&held.join("python3")));
        assert_eq!(searched(&on(&[&folder, &plain]), refused), none);
    }
    let denied = |_: &Path| Err(refusal(libc::EACCES));
    assert_eq!(
        searched(&on(&[&folder, &plain, &held]), denied),
        none,
        "the kernel's own denial skips the stand-in"
    );
}

/// A native executable receives the caller's `argv[0]` unchanged. For a script, the kernel passes
/// the script's path after the interpreter name and any shebang argument. `/usr/bin/cat` rejects
/// `-I` and quotes its `argv[0]` in the `--help` hint on stderr.
#[test]
fn the_child_receives_the_path_the_lookup_found_as_its_first_argument() {
    let cat = Path::new("/usr/bin/cat");
    assert!(
        cat.is_file(),
        "this case links /usr/bin/cat as its stand-in"
    );
    let scratch = Scratch::new("declarations");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory of the stand-in is made");
    let python = bin.join("python3");
    symlink(cat, &python).expect("the stand-in is a link to a program");
    let by_path = format!("'{} --help'", python.display());
    let bare = Command::new(&python)
        .arg0("python3")
        .arg("-I")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .expect("the stand-in starts");
    let bare = String::from_utf8_lossy(&bare.stderr).into_owned();
    assert!(
        bare.contains("'python3 --help'") && !bare.contains(&by_path),
        "this case needs /usr/bin/cat to be GNU coreutils' cat, which names itself by its \
         argv[0] where it refuses an option: {bare}"
    );
    let mut given = environ();
    set(&mut given, "PATH", listed(&[&bin]));
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given);
    let sentence = fault(python_declarations(&sources, "x = 1\n"));
    assert!(
        sentence.starts_with("`python3` exited 1: ") && sentence.contains(&by_path),
        "{sentence}"
    );
}

/// `asked` calls `faccessat2` to check execute access to `path` using the effective user and
/// groups, independently of the probe `located` uses.
fn asked(path: &Path) -> Result<(), Option<i32>> {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path holds no NUL");
    // SAFETY: the number selects `faccessat2(dirfd, pathname, mode, flags)`, which reads the
    // NUL-terminated `name`, which outlives the call, and writes no memory of the caller.
    let answered = unsafe {
        libc::syscall(
            libc::SYS_faccessat2,
            libc::c_long::from(libc::AT_FDCWD),
            name.as_ptr(),
            libc::c_long::from(libc::X_OK),
            libc::c_long::from(libc::AT_EACCESS),
        )
    };
    if answered == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().raw_os_error())
    }
}

/// The kernel denies its owner a file whose one execute bit is the other class's, and permits a
/// process of user 0 any file with an execute bit.
#[test]
fn a_file_the_kernel_denies_is_passed_for_the_stand_in_behind_it() {
    let scratch = Scratch::new("declarations");
    let (denied, held) = (scratch.0.join("denied"), scratch.0.join("held"));
    for directory in [&denied, &held] {
        fs::create_dir(directory).expect("a directory of the case is made");
    }
    script(&denied.join("python3"), "#!/bin/sh\nexit 9\n");
    fs::set_permissions(denied.join("python3"), fs::Permissions::from_mode(0o001))
        .expect("the mode is set");
    let ran = scratch.0.join("ran");
    script(&held.join("python3"), &recording(&ran));
    let mut given = environ();
    set(&mut given, "PATH", listed(&[&denied, &held]));
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given);
    let answered = asked(&denied.join("python3"));
    if answered == Err(Some(libc::EACCES)) {
        assert_eq!(
            located(&sources),
            Ok(held.join("python3")),
            "the kernel denies the first file, so the lookup passes it"
        );
        assert_eq!(
            python_declarations(&sources, "x = 1\n"),
            Ok(BTreeSet::new())
        );
        assert_eq!(started_by(&ran), shown(&held.join("python3")));
        return;
    }
    assert!(
        matches!(answered, Ok(()) | Err(Some(libc::ENOSYS | libc::EPERM))),
        "the kernel grants the file, as it does to user 0, or the host refuses the probe: {answered:?} for real user {}",
        crate::ownership::real_uid()
    );
    assert_eq!(
        located(&sources),
        Ok(denied.join("python3")),
        "the kernel answers {answered:?}, which admits the first file"
    );
}

#[test]
fn a_launcher_variable_in_the_environment_stops_the_start() {
    let scratch = Scratch::new("declarations");
    let (python, ran) = (scratch.0.join("python"), scratch.0.join("ran"));
    script(
        &python,
        &format!(
            "#!/bin/sh\n: > '{}'\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n",
            quoted(&ran)
        ),
    );
    let launchers = ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"];
    let start = |value: Option<&str>| {
        let mut given = environ();
        for name in launchers {
            remove(&mut given, name);
        }
        if let Some((name, value)) = value.and_then(|value| value.split_once('=')) {
            set(&mut given, name, OsString::from(value));
        }
        let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given)
            .with_python(python.clone().into());
        python_declarations(&sources, "x = 1\n")
    };
    for name in launchers {
        assert_eq!(
            fault(start(Some(&format!("{name}=/elsewhere/python3")))),
            format!(
                "{} did not run: the environment sets {name}",
                named(&python)
            )
        );
        assert!(!ran.exists(), "{name}: the stand-in did not start");
    }
    for name in launchers {
        assert_eq!(start(Some(&format!("{name}="))), Ok(BTreeSet::new()));
        assert!(ran.is_file(), "{name} set empty: the stand-in started");
        fs::remove_file(&ran).expect("the marker is removed");
    }
    assert_eq!(start(None), Ok(BTreeSet::new()));
    assert!(ran.is_file(), "both absent: the stand-in started");
}

#[test]
fn a_command_that_names_no_file_did_not_run() {
    let scratch = Scratch::new("declarations");
    let absent = scratch.0.join("absent");
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), environ())
        .with_python(absent.clone().into());
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        format!(
            "{} did not run: No such file or directory (os error 2)",
            named(&absent)
        )
    );
}

#[test]
fn an_exit_of_3_is_a_fault_with_the_last_line_of_standard_error() {
    let (_scratch, python, sources) = standing(
        "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\ndef a\\n'\necho first >&2\necho 'the last line' >&2\nexit 3\n",
    );
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        format!("{} exited 3: the last line", named(&python))
    );
    let (_scratch, python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\nexit 3\n");
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        format!("{} exited 3", named(&python))
    );
}

#[test]
fn a_first_line_of_another_word_is_a_fault() {
    let (_scratch, python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'listed\\ndef a\\n'\n");
    assert_eq!(
        fault(python_declarations(&sources, "def a(): pass\n")),
        format!(
            "{} replied 'listed', which is neither declared nor refused",
            named(&python)
        )
    );
}

#[test]
fn output_that_is_no_utf_8_is_a_fault() {
    let (_scratch, python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\ndef \\377\\n'\n");
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        format!(
            "{} replied with output that is not UTF-8: invalid utf-8 sequence of 1 bytes from index 13",
            named(&python)
        )
    );
}

fn state(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

/// The kernel lists a running child and an unwaited zombie alike among the children of the thread
/// that started it, and drops it from the list at its wait. The list is the file
/// `/proc/thread-self/children`, which a kernel built with `CONFIG_PROC_CHILDREN` provides.
fn children() -> BTreeSet<u32> {
    fs::read_to_string("/proc/thread-self/children")
        .expect("this case needs /proc/thread-self/children (CONFIG_PROC_CHILDREN)")
        .split_whitespace()
        .map(|pid| pid.parse().expect("a child's process id is a number"))
        .collect()
}

struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_child_past_its_limit_is_ended_and_reaped() {
    let scratch = Scratch::new("declarations");
    let python = scratch.0.join("python");
    script(&python, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), environ())
        .with_python(python.clone().into())
        .with_limit(Duration::from_secs(2));
    let before = children();
    let started = Instant::now();
    let found = python_declarations(&sources, "x = 1\n");
    let took = started.elapsed();
    assert_eq!(
        fault(found),
        format!("{} did not run: timed out after 2 seconds", named(&python))
    );
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(20),
        "{took:?}"
    );
    assert_eq!(children(), before, "the timed child is reaped");
    let mut held = Held(
        Command::new(&python)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stand-in starts"),
    );
    let own = held.0.id();
    assert!(children().contains(&own), "a running child is listed");
    held.0.kill().expect("the held stand-in is ended");
    let deadline = Instant::now() + Duration::from_secs(10);
    while state(own) != Some('Z') {
        assert!(
            Instant::now() < deadline,
            "the killed stand-in becomes a zombie"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        children().contains(&own),
        "a killed child is listed until its wait"
    );
    held.0.wait().expect("the held stand-in is reaped");
    assert!(!children().contains(&own), "a waited child is not listed");
}

/// The child receives the first value of each name that `given` holds.
fn entries(given: &Environ) -> Vec<Vec<u8>> {
    let mut entries: Vec<Vec<u8>> = first_of_each(given.clone())
        .iter()
        .map(|(name, value)| [name.as_bytes(), b"=", value.as_bytes()].concat())
        .collect();
    entries.sort();
    entries
}

fn differing(found: &[Vec<u8>], expected: &[Vec<u8>]) -> BTreeSet<String> {
    let name = |entry: &Vec<u8>| {
        let end = entry
            .iter()
            .position(|&byte| byte == b'=')
            .unwrap_or(entry.len());
        String::from_utf8_lossy(&entry[..end]).into_owned()
    };
    let one_side = |from: &[Vec<u8>], other: &[Vec<u8>]| {
        from.iter()
            .filter(|entry| !other.contains(entry))
            .map(name)
            .collect::<Vec<_>>()
    };
    one_side(found, expected)
        .into_iter()
        .chain(one_side(expected, found))
        .collect()
}

#[test]
fn the_child_takes_the_isolated_program_and_the_given_environment_alone() {
    assert!(
        std::env::var_os("PATH").is_some(),
        "the test process holds PATH"
    );
    let scratch = Scratch::new("declarations");
    let (args, seen) = (scratch.0.join("args"), scratch.0.join("environ"));
    let (build, place) = (scratch.0.join("build"), scratch.0.join("place"));
    fs::create_dir(&build).expect("the build directory is made");
    let python = scratch.0.join("python");
    script(
        &python,
        &format!(
            "#!/bin/sh\n/usr/bin/cat > /dev/null\n/usr/bin/printf '%s\\0' \"$@\" > '{}'\n/usr/bin/cat /proc/$$/environ > '{}'\n/usr/bin/pwd -P > '{}'\nprintf 'declared\\n'\n",
            quoted(&args),
            quoted(&seen),
            quoted(&place)
        ),
    );
    let run = |given: &Environ| {
        let sources = Sources::new(scratch.0.clone(), build.clone(), given.clone())
            .with_python(python.clone().into());
        assert_eq!(
            python_declarations(&sources, "x = 1\n"),
            Ok(BTreeSet::new())
        );
        let held = fs::read(&seen).expect("the stand-in wrote its environment");
        let mut held = held
            .split(|&byte| byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>();
        held.sort();
        let expected = entries(given);
        assert!(
            held == expected,
            "the child's environment differs from the given one in {:?}",
            differing(&held, &expected)
        );
    };
    let mut given = environ();
    remove(&mut given, "PATH");
    set(
        &mut given,
        "KESTRIKE_DECLARATIONS_PROBE",
        OsString::from("given"),
    );
    run(&given);
    let written = fs::read(&args).expect("the stand-in wrote its arguments");
    let written: Vec<&[u8]> = written.split(|&byte| byte == 0).collect();
    assert_eq!(
        written,
        [&b"-I"[..], b"-B", b"-c", PROGRAM.as_bytes(), b""],
        "the arguments, each behind its NUL"
    );
    let started_in = fs::read_to_string(&place).expect("the stand-in wrote its directory");
    assert_eq!(started_in.strip_suffix('\n'), build.to_str());
    set(
        &mut given,
        "PATH",
        std::env::var_os("PATH").expect("PATH is set"),
    );
    run(&given);
}

#[test]
fn the_program_lists_declarations_and_refuses_a_malformed_source_under_the_host_python() {
    assert!(
        Path::new("/usr/bin/python3").is_file(),
        "this case runs the program under /usr/bin/python3, which this host does not hold"
    );
    let scratch = Scratch::new("declarations");
    let (bin, here) = (scratch.0.join("bin"), scratch.0.join("here"));
    for directory in [&bin, &here] {
        fs::create_dir(directory).expect("a directory of the case is made");
    }
    let ran = here.join("ran");
    let shown = quoted(&here);
    script(
        &bin.join("python3"),
        &format!("#!/bin/sh\n: > '{shown}/ran' && cd '{shown}' && exec /usr/bin/python3 \"$@\"\n"),
    );
    let mut env = environ();
    set(&mut env, "PATH", listed(&[&bin]));
    set(&mut env, "PYTHONPATH", listed(&[&here]));
    fs::write(
        here.join("ast.py"),
        "raise SystemExit('the ast of the scratch directory ran')\n",
    )
    .expect("the module of the scratch directory is written");
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), env);
    let source = here.join("source.py");
    fs::write(
        &source,
        "raise SystemExit('the source ran')\n\n\ndef top():\n    pass\n\n\nclass Outer:\n    def method(self):\n        pass\n\n    \
         class Inner:\n        def deep(self):\n            pass\n\n\nasync def later():\n    \
         pass\n\n\ndef holder():\n    def hidden():\n        pass\n",
    )
    .expect("the source is written");
    let content = fs::read_to_string(&source).expect("the source is read");
    let expected: BTreeSet<Text> = [
        "def top",
        "class Outer",
        "def method",
        "class Inner",
        "def deep",
        "def later",
        "def holder",
    ]
    .into_iter()
    .map(Text::from)
    .collect();
    assert_eq!(python_declarations(&sources, &content), Ok(expected));
    assert!(
        ran.is_file(),
        "the stand-in on the given PATH started the interpreter"
    );
    for malformed in ["def (:\n", "x = 1\0\n"] {
        let refusal =
            python_declarations(&sources, malformed).expect_err("a malformed source is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
        let sentence = refusal.sentence().to_string();
        let reason = sentence
            .strip_prefix("does not parse as Python: ")
            .unwrap_or_else(|| panic!("{sentence:?}"));
        assert!(!reason.is_empty(), "the parser gives a reason");
    }
}

#[test]
fn the_recorded_replies_were_recorded_from_this_program() {
    let Value::Object(recorded) = sources_support::recorded("recorded") else {
        panic!("the recorded document names its recording");
    };
    let Some(Value::String(digest)) = recorded.get("program_sha256") else {
        panic!("the recording names the digest of its program");
    };
    assert_eq!(*digest, hexdigest(PROGRAM.as_bytes()).as_str());
}
