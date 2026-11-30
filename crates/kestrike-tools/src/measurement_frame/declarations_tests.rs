use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{PROGRAM, admitted, located, physical, python_declarations};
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
    script(&broken.join("python3"), "#!/absent/interpreter\n");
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
fn a_relative_build_directory_is_a_fault_where_a_path_entry_would_stand_under_it() {
    let scratch = Scratch::new("declarations");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory of the stand-in is made");
    let ran = scratch.0.join("ran");
    script(&bin.join("python3"), &recording(&ran));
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
    let sentence = "`python3` did not run: the build directory is relative, and a relative or empty entry of the PATH in the environment is taken under it";
    let relatives: [&[&Path]; 3] = [
        &[Path::new("bin")],
        &[Path::new("")],
        &[&bin, Path::new("bin")],
    ];
    for entries in relatives {
        let sources = on(&relative, entries);
        assert_eq!(
            fault(python_declarations(&sources, "x = 1\n")),
            sentence,
            "the entries {entries:?}"
        );
        assert!(
            !ran.exists(),
            "the entries {entries:?}: no stand-in started"
        );
    }
    for (build, entry) in [(scratch.0.as_path(), Path::new("bin")), (&relative, &bin)] {
        assert_eq!(
            python_declarations(&on(build, &[entry]), "x = 1\n"),
            Ok(BTreeSet::new()),
            "{} with {}",
            build.display(),
            entry.display()
        );
        assert_eq!(
            fs::read(&ran).expect("the stand-in wrote its path"),
            bin.join("python3").as_os_str().as_bytes()
        );
        fs::remove_file(&ran).expect("the marker is removed");
    }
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
            "the directory {} of the file found on the PATH does not resolve: No such file or directory (os error 2)",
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
/// that started it, and drops it from the list at its wait.
fn children() -> BTreeSet<u32> {
    fs::read_to_string("/proc/thread-self/children")
        .expect("the children of the thread are listed")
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
