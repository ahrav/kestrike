use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{PROGRAM, python_declarations};
use crate::environ::{Environ, remove, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::Value;
use crate::measurement_frame::Sources;
use crate::measurement_frame::sources_support::{self, reaped};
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

#[test]
fn a_reply_of_declared_with_no_line_is_the_empty_set() {
    let (_scratch, _python, sources) =
        standing("#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n");
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    let (_scratch, _python, sources) = standing(
        "#!/bin/sh\n/usr/bin/cat > /dev/null\nprintf 'declared\\ndef a\\nclass B\\ndef a\\n'\n",
    );
    let found: BTreeSet<Text> = ["def a", "class B"].into_iter().map(Text::from).collect();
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
    let shown = ran.to_str().expect("a scratch path is UTF-8");
    assert!(!shown.contains('\''), "{shown} is quoted whole");
    script(
        &bin.join("python3"),
        &format!("#!/bin/sh\n: > '{shown}'\n/usr/bin/cat > /dev/null\nprintf 'declared\\n'\n"),
    );
    let mut given = environ();
    remove(&mut given, "PATH");
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given.clone());
    assert_eq!(
        fault(python_declarations(&sources, "x = 1\n")),
        "`python3` did not run: a command named without a slash needs a PATH in the environment"
    );
    assert!(!ran.exists(), "no child started");
    set(&mut given, "PATH", bin.into_os_string());
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), given);
    assert_eq!(
        python_declarations(&sources, "x = 1\n"),
        Ok(BTreeSet::new())
    );
    assert!(ran.is_file(), "the stand-in on the given PATH started");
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

fn pid_in(file: &Path) -> Option<u32> {
    let text = fs::read_to_string(file).ok()?;
    text.strip_suffix('\n')?.parse().ok()
}

fn state(pid: u32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(") ")?.1.chars().next()
}

struct Held(Option<Child>);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn a_child_past_its_limit_is_ended_and_reaped() {
    let scratch = Scratch::new("declarations");
    let pid = scratch.0.join("pid");
    let python = scratch.0.join("python");
    let shown = pid.to_str().expect("a scratch path is UTF-8");
    assert!(!shown.contains('\''), "{shown} is quoted whole");
    script(
        &python,
        &format!("#!/bin/sh\necho $$ > '{shown}'\nexec /usr/bin/sleep 30\n"),
    );
    let sources = Sources::new(scratch.0.clone(), scratch.0.clone(), environ())
        .with_python(python.clone().into())
        .with_limit(Duration::from_millis(300));
    let started = Instant::now();
    let found = python_declarations(&sources, "x = 1\n");
    let took = started.elapsed();
    assert_eq!(
        fault(found),
        format!(
            "{} did not run: timed out after 0.3 seconds",
            named(&python)
        )
    );
    assert!(
        took >= Duration::from_millis(300) && took < Duration::from_secs(20),
        "{took:?}"
    );
    let ended = pid_in(&pid).expect(
        "the stand-in wrote its process id before the limit of 300 ms; a start slower than that \
         under load leaves no id",
    );
    assert!(reaped(ended), "the process {ended} is gone and reaped");
    fs::remove_file(&pid).expect("the first process id is removed");
    let mut held = Held(Some(
        Command::new(&python)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the stand-in starts"),
    ));
    let child = held.0.as_mut().expect("the held stand-in is held");
    let deadline = Instant::now() + Duration::from_secs(10);
    let own = loop {
        if let Some(own) = pid_in(&pid) {
            break own;
        }
        assert!(
            Instant::now() < deadline,
            "the held stand-in writes its process id"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(own, child.id());
    let live = reaped(own);
    child.kill().expect("the held stand-in is ended");
    let deadline = Instant::now() + Duration::from_secs(10);
    while state(own) != Some('Z') {
        assert!(
            Instant::now() < deadline,
            "the killed stand-in becomes a zombie"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let unwaited = reaped(own);
    let mut child = held.0.take().expect("the held stand-in is held");
    child.wait().expect("the held stand-in is reaped");
    assert!(!live, "a held stand-in has its entry");
    assert!(
        !unwaited,
        "a killed stand-in keeps its entry until its wait"
    );
    assert!(reaped(own), "a waited stand-in has no entry");
}

#[test]
fn the_child_takes_the_isolated_program_and_the_given_environment_alone() {
    assert!(
        std::env::var_os("PATH").is_some(),
        "the test process holds PATH"
    );
    let scratch = Scratch::new("declarations");
    let shown = scratch.0.to_str().expect("a scratch path is UTF-8");
    assert!(!shown.contains('\''), "{shown} is quoted whole");
    let (args, seen) = (scratch.0.join("args"), scratch.0.join("environ"));
    let (build, place) = (scratch.0.join("build"), scratch.0.join("place"));
    fs::create_dir(&build).expect("the build directory is made");
    let python = scratch.0.join("python");
    script(
        &python,
        &format!(
            "#!/bin/sh\n/usr/bin/cat > /dev/null\n/usr/bin/printf '%s\\0' \"$@\" > '{}'\n/usr/bin/cat /proc/$$/environ > '{}'\n/usr/bin/pwd -P > '{}'\nprintf 'declared\\n'\n",
            args.display(),
            seen.display(),
            place.display()
        ),
    );
    let run = |given: Environ| {
        let sources = Sources::new(scratch.0.clone(), build.clone(), given)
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
        held
    };
    let entries = |given: &Environ| {
        let mut entries: Vec<Vec<u8>> = given
            .iter()
            .map(|(name, value)| [name.as_bytes(), b"=", value.as_bytes()].concat())
            .collect();
        entries.sort();
        entries
    };
    let mut given = environ();
    remove(&mut given, "PATH");
    set(
        &mut given,
        "KESTRIKE_DECLARATIONS_PROBE",
        OsString::from("given"),
    );
    let isolated = run(given.clone());
    assert_eq!(
        isolated,
        entries(&given),
        "the child holds the given environment alone"
    );
    let written = fs::read(&args).expect("the stand-in wrote its arguments");
    let written: Vec<&[u8]> = written.split(|&byte| byte == 0).collect();
    assert_eq!(
        written,
        [&b"-I"[..], b"-B", b"-c", PROGRAM.as_bytes(), b""],
        "the arguments, each behind its NUL"
    );
    assert!(isolated.contains(&b"KESTRIKE_DECLARATIONS_PROBE=given".to_vec()));
    assert!(!isolated.iter().any(|entry| entry.starts_with(b"PATH=")));
    let started_in = fs::read_to_string(&place).expect("the stand-in wrote its directory");
    assert_eq!(started_in.strip_suffix('\n'), build.to_str());
    set(
        &mut given,
        "PATH",
        std::env::var_os("PATH").expect("PATH is set"),
    );
    let pathed = run(given.clone());
    assert_eq!(pathed, entries(&given), "the child holds the given PATH");
    assert!(pathed.iter().any(|entry| entry.starts_with(b"PATH=")));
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
    let shown = here.to_str().expect("a scratch path is UTF-8");
    assert!(!shown.contains('\''), "{shown} is quoted whole");
    let ran = here.join("ran");
    script(
        &bin.join("python3"),
        &format!("#!/bin/sh\n: > '{shown}/ran' && cd '{shown}' && exec /usr/bin/python3 \"$@\"\n"),
    );
    let mut env = environ();
    set(&mut env, "PATH", bin.into_os_string());
    set(&mut env, "PYTHONPATH", here.clone().into_os_string());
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
