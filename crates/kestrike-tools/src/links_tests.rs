//! The cases start a stand-in `python3`, a `bash` script in posix mode in a directory that is the
//! whole `PATH`; `bash` because the answers' descriptor can have a number of two digits, which a
//! POSIX `sh` cannot redirect. It prints one line on each of its descriptors 1 and 2, which are the
//! standard error its case gave, moves the answers' descriptor to its descriptor 1, and writes its
//! process id, its own record of `/proc` and its arguments beside itself. A body then prints the file
//! `0` as the load's answer and, for request `k`, keeps the request in `request.k` and prints the
//! file `k`. No stand-in signals another process. A child is found gone by its id together with its
//! start time, field 22 of `/proc/<id>/stat`, or by the exit status that only the module's own wait
//! can give.

use std::ffi::OsStr;
use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::time::Instant;

use super::{Definitions, ENDING, Failed, Failure, Half, Links, Source, Started, start};
use crate::environ::Environ;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::text::Text;

/// The stand-in's first lines.
const PRELUDE: &str = r#"#!/bin/bash --posix
d=${0%/*}
printf 'on descriptor 1\n'
printf 'on descriptor 2\n' >&2
for a; do :; done
eval "exec 1>&$a $a>&-" || exit 107
printf '%s\n' "$$" > "$d/pid" || exit 101
/bin/cat "/proc/$$/stat" > "$d/stat" || exit 101
printf '%s\n' "$@" > "$d/args" || exit 101
"#;

/// The stand-in's answers, one file a request; it exits 0 where a request has no file, and falls
/// through at the end of its input.
const ANSWERS: &str = r#"/bin/cat "$d/0" || exit 102
k=1
while IFS= read -r request; do
    printf '%s\n' "$request" > "$d/request.$k" || exit 103
    [ -e "$d/$k" ] || exit 0
    /bin/cat "$d/$k" || exit 104
    k=$((k + 1))
done
"#;

const KILLED: &str = "; the module sent SIGKILL to `python3` and reaped it";
const SHAPE: &str = "an answer of `python3` has another shape than its request reads";
const NUMBER: &str = "an answer of `python3` has another number than its request's";
const CLOSED: &str = "`python3` closed its answers before an answer was whole";
const UNWRITTEN: &str = "a request to `python3` cannot be written: Broken pipe (os error 32)";

/// The load's answer of a loaded root.
const LOADED: &str = "{\"n\": 0, \"ok\": null}\n";

/// A body that answers the load and one request, reads nothing more, and stays: only a signal ends it
/// before 60 s.
const ONE_THEN_STAY: &str =
    "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";

/// A stand-in in a directory of its own, the root it is started for and the environment that names it.
struct Stand {
    scratch: Scratch,
    env: Environ,
}

impl Stand {
    /// `new` writes the stand-in with `body` after its first lines, and each of `answers` as the file
    /// of its number. The directory is one entry of `PATH`, so no other `python3` can start.
    fn new(label: &str, body: &str, answers: &[&str]) -> Self {
        let scratch = Scratch::new(label);
        assert!(
            !scratch.0.as_os_str().as_bytes().contains(&b':'),
            "{} is no single entry of `PATH`",
            scratch.0.display()
        );
        crate::fixtures::tests::script(&scratch.0.join("python3"), &format!("{PRELUDE}{body}"));
        for (number, answer) in answers.iter().enumerate() {
            fs::write(scratch.0.join(number.to_string()), answer).expect("an answer is written");
        }
        fs::create_dir(scratch.0.join("root")).expect("the root is made");
        let env = vec![("PATH".into(), scratch.0.clone().into_os_string())];
        Self { scratch, env }
    }

    fn start(&self) -> Result<Started, Failure> {
        start(&self.scratch.0.join("root"), &self.env, null())
    }

    /// `identity` is the id and the start time the stand-in recorded before its first answer.
    fn identity(&self) -> (String, String) {
        let pid = self.read("pid").trim().to_owned();
        let started = field_22(&self.read("stat")).expect("the stand-in recorded its start time");
        (pid, started)
    }

    /// `loaded` starts the child, which must load, and returns its handle with its id and start time.
    /// The control arm of every check that a child is gone: while the handle holds it, `/proc` gives
    /// the start time the stand-in recorded.
    fn loaded(&self) -> (Links, String, String) {
        let Ok(Started::Loaded(links)) = self.start() else {
            panic!("the stand-in loads");
        };
        let (pid, started) = self.identity();
        assert_eq!(
            start_time(&pid),
            Some(started.clone()),
            "the held child is found"
        );
        (links, pid, started)
    }

    /// Whether the child the stand-in recorded is gone.
    fn left(&self) -> bool {
        let (pid, started) = self.identity();
        gone(&pid, &started)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.scratch.0.join(name)).expect("the stand-in's file reads")
    }
}

/// `null` is the null device open for writing, the children's standard error.
fn null() -> OwnedFd {
    fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("the null device opens")
        .into()
}

/// `field_22` is the start time in a record of `/proc/<pid>/stat`.
fn field_22(stat: &str) -> Option<String> {
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19).map(str::to_owned)
}

/// `start_time` is field 22 of `/proc/<pid>/stat`, or `None` where no process has the id.
fn start_time(pid: &str) -> Option<String> {
    field_22(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// `gone` holds once no process has the id `pid` with the start time `started`; a zombie still has
/// both.
fn gone(pid: &str, started: &str) -> bool {
    start_time(pid).as_deref() != Some(started)
}

fn text(text: &str) -> Text {
    Text::from(text)
}

fn texts(items: &[&str]) -> Vec<Text> {
    items.iter().copied().map(Text::from).collect()
}

fn raised(class: &str, error: &str) -> Failed {
    Failed::Exception {
        class: text(class),
        text: text(error),
    }
}

/// `sentence` is the failure's text, which is UTF-8.
fn sentence(failure: &Failure) -> &str {
    failure.0.to_str().expect("the sentence is UTF-8")
}

/// The child starts as `python3 -I -B -c <question> <root> <answers>`, the last a descriptor above 2,
/// with the caller's environment as its whole environment: the variable the case adds reaches it,
/// and a variable of the test process, where it holds one the shell does not set, does not. The
/// stand-in's lines on its descriptors 1 and 2 both reach the standard error the case gave, so the
/// answers travel on neither. The question's text, which no case runs, takes its answers' descriptor
/// from its second argument and writes each answer to it.
#[test]
fn the_start_passes_its_arguments_the_environment_and_the_standard_error() {
    let body = format!("export -p > \"$d/env\" || exit 105\n{ANSWERS}");
    let mut stand = Stand::new("links-args", &body, &[LOADED]);
    stand
        .env
        .push(("KESTRIKE_LINKS_PROBE".into(), "given".into()));
    let errors = fs::File::create_new(stand.scratch.0.join("errors")).expect("the errors file");
    let root = stand.scratch.0.join("root");
    let Ok(Started::Loaded(links)) = start(&root, &stand.env, errors.into()) else {
        panic!("the stand-in loads");
    };
    assert_eq!(links.close(), Ok(()));
    assert_eq!(stand.read("errors"), "on descriptor 1\non descriptor 2\n");
    let args = stand.read("args");
    let (fixed, answers) = args
        .trim_end()
        .rsplit_once('\n')
        .expect("the arguments hold the descriptor last");
    assert_eq!(
        fixed,
        format!(
            "-I\n-B\n-c\n{}\n{}",
            super::question::QUESTION,
            root.display()
        )
    );
    assert!(
        answers.parse::<i32>().is_ok_and(|number| number > 2),
        "{answers}"
    );
    assert!(super::question::QUESTION.contains("answers = int(sys.argv[2])\n"));
    assert!(super::question::QUESTION.contains("os.write(answers, data)"));
    let exported = stand.read("env");
    let names: Vec<&str> = exported
        .lines()
        .filter_map(|line| line.strip_prefix("export "))
        .filter_map(|rest| rest.split(['=', ' ']).next())
        .collect();
    assert!(names.contains(&"KESTRIKE_LINKS_PROBE"), "{exported}");
    let shell = [
        "PATH",
        "KESTRIKE_LINKS_PROBE",
        "PWD",
        "OLDPWD",
        "SHLVL",
        "_",
    ];
    assert!(names.iter().all(|name| shell.contains(name)), "{exported}");
    let own = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .find(|name| !shell.contains(&name.as_str()));
    if let Some(own) = own {
        assert!(
            !names.contains(&own.as_str()),
            "{own} stays in the test process"
        );
    }
}

/// `varied` is `len` letters that repeat only every 26, so a dropped or doubled part changes the text.
fn varied(len: usize) -> String {
    (0..len)
        .map(|at| char::from(b'a' + u8::try_from(at % 26).expect("a letter's index")))
        .collect()
}

/// Each request goes out as one JSON line under its number, a path of bytes outside UTF-8 among
/// them, and each answer is read to its values, one of several megabytes among them; the child is
/// reaped at the close.
#[test]
fn each_request_is_answered_with_its_values() {
    let big = varied(3 << 20);
    let file =
        format!("{{\"n\": 4, \"ok\": {{\"code\": \"{big}\", \"masked\": \"\\u00e9{big}\"}}}}\n");
    let stand = Stand::new(
        "links-values",
        ANSWERS,
        &[
            LOADED,
            "{\"n\": 1, \"ok\": {\"names\": [\"Init\", \"Next\"], \"next\": \"Init \\\\/ B\"}}\n",
            "{\"n\": 2, \"ok\": [[\"Init\"], [], [\"B\", \"C\"]]}\n",
            "{\"n\": 3, \"ok\": [null, [\"A\", \"B\"], null]}\n",
            &file,
            "{\"n\": 5, \"ok\": {\"names\": [\"Init\"], \"next\": null}}\n",
        ],
    );
    let (mut links, pid, started) = stand.loaded();
    assert_eq!(
        links.definitions(&text("Next == \u{e9}")),
        Ok(Ok(Definitions {
            names: texts(&["Init", "Next"]),
            next: Some(text("Init \\/ B")),
        }))
    );
    assert_eq!(
        links.identifiers(&texts(&["Init", "", "B C"])),
        Ok(Ok(vec![texts(&["Init"]), Vec::new(), texts(&["B", "C"])]))
    );
    assert_eq!(
        links.cases(&text("Lifecycle.tla")),
        Ok(Ok(vec![None, Some(texts(&["A", "B"])), None]))
    );
    let resolved = stand
        .scratch
        .0
        .join(OsStr::from_bytes(b"root/a\xff\xc3\xa9\".rs"));
    assert_eq!(
        links.file(&text("src/a.rs"), &resolved),
        Ok(Ok(Source {
            code: text(&big),
            masked: text(&format!("\u{e9}{big}")),
        }))
    );
    assert_eq!(
        links.definitions(&text("Init == 1")),
        Ok(Ok(Definitions {
            names: texts(&["Init"]),
            next: None,
        }))
    );
    assert_eq!(links.close(), Ok(()));
    assert!(gone(&pid, &started), "the closed child is reaped");
    let plain = [1, 2, 3, 5].map(|k| stand.read(&format!("request.{k}")));
    assert_eq!(
        plain,
        [
            "{\"n\": 1, \"ask\": \"definitions\", \"text\": \"Next == \\u00e9\"}\n",
            "{\"n\": 2, \"ask\": \"identifiers\", \"texts\": [\"Init\", \"\", \"B C\"]}\n",
            "{\"n\": 3, \"ask\": \"cases\", \"name\": \"Lifecycle.tla\"}\n",
            "{\"n\": 5, \"ask\": \"definitions\", \"text\": \"Init == 1\"}\n",
        ]
    );
    let sent = stand.read("request.4");
    assert!(sent.contains("a\\udcff\\u00e9\\\".rs\"}"), "{sent}");
    let Ok(Value::Object(request)) = crate::json::parse(&sent) else {
        panic!("the file request is JSON: {sent}");
    };
    assert_eq!(
        request.get("resolved"),
        Some(&Value::String(Text::from_os(resolved.as_os_str())))
    );
    assert_eq!(request.get("cited"), Some(&Value::String(text("src/a.rs"))));
}

/// A request of a megabyte, more than a pipe holds, reaches a child that reads it whole before it
/// answers, while the module reads the answers.
#[test]
fn a_request_longer_than_a_pipe_reaches_the_child_whole() {
    let body = "/bin/cat \"$d/0\"\n/usr/bin/head -n 1 > \"$d/request.1\" || exit 106\n/bin/cat \"$d/1\"\nexit 0\n";
    let stand = Stand::new(
        "links-long",
        body,
        &[LOADED, "{\"n\": 1, \"ok\": [null]}\n"],
    );
    let (mut links, ..) = stand.loaded();
    let long = varied(1 << 20);
    assert_eq!(links.cases(&text(&long)), Ok(Ok(vec![None])));
    assert_eq!(links.close(), Ok(()));
    assert_eq!(
        stand.read("request.1"),
        format!("{{\"n\": 1, \"ask\": \"cases\", \"name\": \"{long}\"}}\n")
    );
}

/// A failed step is an answer of its kind: an `Exception`, a `SystemExit`, an error whose rendering
/// raised, or another type. The decoder reads a `TypeError` of the `cases` step as any exception.
/// A failed step of a file names its half, and the child answers the next request.
#[test]
fn a_failed_step_of_each_kind_is_an_answer_and_the_child_answers_on() {
    let stand = Stand::new(
        "links-failed",
        ANSWERS,
        &[
            LOADED,
            "{\"n\": 1, \"failed\": {\"kind\": \"exception\", \"class\": \"AttributeError\", \"text\": \"no definitions\"}}\n",
            "{\"n\": 2, \"failed\": {\"kind\": \"exit\", \"class\": \"SystemExit\", \"text\": \"0\"}}\n",
            "{\"n\": 3, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
            "{\"n\": 4, \"failed\": {\"kind\": \"exception\", \"class\": \"TypeError\", \"text\": \"a coverage name is a int\"}}\n",
            "{\"n\": 5, \"step\": \"read\", \"failed\": {\"kind\": \"exception\", \"class\": \"Refusal\", \"text\": \"a.rs:2 opens\"}}\n",
            "{\"n\": 6, \"step\": \"mask\", \"failed\": {\"kind\": \"type\", \"class\": \"NoneType\"}}\n",
            "{\"n\": 7, \"failed\": {\"kind\": \"rendering\", \"class\": \"ValueError\", \"text\": \"bad str\"}}\n",
            "{\"n\": 8, \"ok\": [[\"A\"]]}\n",
        ],
    );
    let (mut links, ..) = stand.loaded();
    assert_eq!(
        links.definitions(&text("x")),
        Ok(Err(raised("AttributeError", "no definitions")))
    );
    assert_eq!(
        links.cases(&text("x")),
        Ok(Err(Failed::Exit {
            class: text("SystemExit"),
            text: text("0"),
        }))
    );
    let typed = |class: &str| Failed::Type { class: text(class) };
    assert_eq!(links.definitions(&text("x")), Ok(Err(typed("list"))));
    assert_eq!(
        links.cases(&text("Lifecycle.tla")),
        Ok(Err(raised("TypeError", "a coverage name is a int")))
    );
    let path = stand.scratch.0.join("root/a.rs");
    assert_eq!(
        links.file(&text("a.rs"), &path),
        Ok(Err((Half::Read, raised("Refusal", "a.rs:2 opens"))))
    );
    assert_eq!(
        links.file(&text("a.rs"), &path),
        Ok(Err((Half::Mask, typed("NoneType"))))
    );
    assert_eq!(
        links.cases(&text("x")),
        Ok(Err(Failed::Rendering {
            class: text("ValueError"),
            text: text("bad str"),
        }))
    );
    assert_eq!(links.cases(&text("x")), Ok(Ok(vec![Some(texts(&["A"]))])));
    assert_eq!(links.close(), Ok(()));
}

/// A failed load of the runner or of the judge is the start's answer, after the child's exit, as is
/// a load whose error could not be rendered; the child is reaped. An exit other than 0 after it is
/// the child's failure, a status that only the module's wait gives, and the sentence keeps the
/// load's file and error.
#[test]
fn a_failed_load_of_the_runner_or_the_judge_is_the_answer_of_the_start() {
    let after =
        "the load of tla/check.py raised: invalid syntax; `python3` exited 3 once its input closed";
    for (file, status, outcome) in [
        ("tla/check.py", 0, None),
        ("scripts/judge-verus.py", 0, None),
        ("tla/check.py", 3, Some(after)),
    ] {
        let answer = format!(
            "{{\"n\": 0, \"failed\": {{\"file\": \"{file}\", \"text\": \"invalid syntax\"}}}}\n"
        );
        let body = format!("/bin/cat \"$d/0\"\nexit {status}\n");
        let stand = Stand::new("links-load", &body, &[&answer]);
        match (stand.start(), outcome) {
            (
                Ok(Started::Refused {
                    file: failed,
                    error,
                }),
                None,
            ) => {
                assert_eq!((failed, error), (file, text("invalid syntax")));
            }
            (Err(failure), Some(sentence)) => assert_eq!(failure, Failure(text(sentence))),
            (other, _) => panic!("{file} {status}: {other:?}"),
        }
        assert!(stand.left(), "the child is reaped");
    }
    let answer = "{\"n\": 0, \"failed\": {\"file\": \"tla/check.py\", \"kind\": \"rendering\", \"class\": \"ValueError\", \"text\": \"bad str\"}}\n";
    let stand = Stand::new("links-load", "/bin/cat \"$d/0\"\nexit 0\n", &[answer]);
    let Ok(Started::Unrendered {
        file,
        class,
        text: error,
    }) = stand.start()
    else {
        panic!("the load's error was not rendered");
    };
    assert_eq!(
        (file, class, error),
        ("tla/check.py", text("ValueError"), text("bad str"))
    );
    assert!(stand.left(), "the child is reaped");
}

/// A load's answer of another number or shape is refused, and the module's SIGKILL ends the child,
/// which reads nothing and would stay for 60 s.
#[test]
fn a_refused_load_answer_stops_and_reaps_the_child() {
    for (answer, sentence) in [
        ("{\"n\": 1, \"ok\": null}\n", NUMBER),
        ("{\"n\": 0, \"ok\": 1}\n", SHAPE),
        (
            "{\"n\": 0, \"failed\": {\"file\": \"x.py\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
        (
            "{\"n\": 0, \"failed\": {\"file\": \"tla/check.py\", \"kind\": \"exit\", \"class\": \"X\", \"text\": \"t\"}}\n",
            SHAPE,
        ),
    ] {
        let stand = Stand::new(
            "links-load-refused",
            "/bin/cat \"$d/0\"\nexec /bin/sleep 60\n",
            &[answer],
        );
        let asked = Instant::now();
        assert_eq!(
            stand.start().map(drop),
            Err(Failure(text(&format!("{sentence}{KILLED}"))))
        );
        assert!(asked.elapsed() < ENDING, "the module ends the child itself");
        assert!(stand.left(), "the child is reaped");
    }
}

/// With no `python3` on the `PATH` the start fails with one sentence and no child.
#[test]
fn no_python3_on_the_path_is_a_failed_start() {
    let scratch = Scratch::new("links-none");
    let env = vec![("PATH".into(), scratch.0.clone().into_os_string())];
    let Err(failure) = start(&scratch.0, &env, null()) else {
        panic!("no child starts");
    };
    assert!(
        sentence(&failure).starts_with("`python3` cannot be started: No such file or directory"),
        "{failure}"
    );
}

/// A child that ends on its own gives its status or its signal, which only the module's wait reads:
/// before its first answer, by a signal it sends itself, and after it closed its input while a
/// request of a megabyte was being written to it, whether the write or the read meets its end first.
#[test]
fn a_child_that_ends_on_its_own_gives_its_status() {
    for (body, ending) in [
        ("exit 4\n", "exited 4"),
        ("kill -KILL $$\n", "was ended by signal 9"),
    ] {
        let stand = Stand::new("links-exit", body, &[]);
        assert_eq!(
            stand.start().map(drop),
            Err(Failure(text(&format!("{CLOSED} and {ending}"))))
        );
        assert!(stand.left(), "the child is reaped");
    }
    let stand = Stand::new(
        "links-exit-input",
        "/bin/cat \"$d/0\"\nexec 0<&-\nexit 6\n",
        &[LOADED],
    );
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    let Err(failure) = links.cases(&text(&varied(1 << 20))) else {
        panic!("the child ended");
    };
    let own = format!("{CLOSED} and exited 6");
    assert!(
        [own.clone(), format!("{UNWRITTEN}; {own}")].contains(&sentence(&failure).to_owned()),
        "{failure}"
    );
    assert!(
        asked.elapsed() < ENDING,
        "the child's own exit ends the wait"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A child that exits while a process it started holds its answers open is reported with its own
/// status, well inside [`ENDING`]: the module reads the exit apart from the answers' end.
#[test]
fn a_child_whose_own_child_holds_its_answers_gives_its_status() {
    let stand = Stand::new("links-held", "/bin/sleep 20 &\nexit 7\n", &[]);
    let asked = Instant::now();
    assert_eq!(
        stand.start().map(drop),
        Err(Failure(text(
            "`python3` ended before an answer was whole while another process held its answers \
             open, and exited 7"
        )))
    );
    assert!(
        asked.elapsed() < ENDING,
        "the exit is read while the answers stay open"
    );
    assert!(stand.left(), "the child is reaped");
}

/// Once the answers end, the module closes the child's input: a child that closed its answers and
/// reads its input to the end exits with its own status inside [`ENDING`].
#[test]
fn the_end_of_the_answers_closes_the_input_of_the_child() {
    let body = "/bin/cat \"$d/0\"\nexec 1>&-\nwhile IFS= read -r request; do :; done\nexit 9\n";
    let stand = Stand::new("links-input", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!("{CLOSED} and exited 9"))))
    );
    assert!(asked.elapsed() < ENDING, "the closed input ends the child");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A child that closes its answers between two requests, or ends in the middle of an answer, gives
/// its own status; each later request and the close repeat the sentence.
#[test]
fn answers_closed_between_requests_or_cut_in_the_middle_give_the_status_of_the_child() {
    let between = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexit 5\n";
    let cut = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nIFS= read -r request\n/bin/cat \"$d/2\"\nexit 0\n";
    let one = "{\"n\": 1, \"ok\": [null]}\n";
    let cases: [(&str, &[&str], &str); 2] = [
        (between, &[LOADED, one], "exited 5"),
        (cut, &[LOADED, one, "{\"n\": 2, \"ok"], "exited 0"),
    ];
    for (body, answers, ending) in cases {
        let stand = Stand::new("links-closed", body, answers);
        let (mut links, pid, started) = stand.loaded();
        assert_eq!(links.cases(&text("x")), Ok(Ok(vec![None])));
        let sentence = Failure(text(&format!("{CLOSED} and {ending}")));
        assert_eq!(links.cases(&text("x")), Err(sentence.clone()));
        assert!(gone(&pid, &started), "the child is reaped");
        assert_eq!(links.definitions(&text("x")), Err(sentence.clone()));
        assert_eq!(links.close(), Err(sentence));
    }
}

/// An answer that is no JSON, repeats a key, has another shape for its request or another number,
/// above or below, or comes twice, ends the child by the module's SIGKILL, well inside [`ENDING`],
/// and the sentence says so; the child reads nothing more and would stay for 60 s.
#[test]
fn a_refused_answer_stops_and_reaps_the_child() {
    let json = "an answer of `python3` is no JSON: ";
    let twice = "`python3` wrote more than one answer to a request";
    let rows = [
        ('c', "not json\n", json),
        ('c', "{\"n\": 1, \"ok\": [], \"ok\": []}\n", json),
        ('c', "{\"n\": 1, \"ok\": 7}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [7]}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [[\"A\", 1]]}\n", SHAPE),
        ('c', "{\"n\": 1}\n", SHAPE),
        ('c', "{\"n\": \"1\", \"ok\": []}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [], \"extra\": 1}\n", SHAPE),
        ('c', "{\"n\": 1, \"ok\": [], \"step\": \"read\"}\n", SHAPE),
        (
            'c',
            "{\"n\": 1, \"ok\": [], \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\", \"text\": \"\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\", \"more\": 1}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"exit\", \"class\": \"X\"}}\n",
            SHAPE,
        ),
        (
            'c',
            "{\"n\": 1, \"failed\": {\"kind\": \"other\", \"class\": \"X\", \"text\": \"\"}}\n",
            SHAPE,
        ),
        ('c', "{\"n\": 2, \"ok\": []}\n", NUMBER),
        ('c', "{\"n\": 0, \"ok\": []}\n", NUMBER),
        (
            'c',
            "{\"n\": 1, \"ok\": []}\n{\"n\": 2, \"ok\": []}\n",
            twice,
        ),
        ('d', "{\"n\": 1, \"ok\": {\"names\": [\"A\"]}}\n", SHAPE),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": \"A\", \"next\": null}}\n",
            SHAPE,
        ),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": [], \"next\": 1}}\n",
            SHAPE,
        ),
        (
            'd',
            "{\"n\": 1, \"ok\": {\"names\": [], \"next\": null, \"more\": 1}}\n",
            SHAPE,
        ),
        ('i', "{\"n\": 1, \"ok\": [[\"A\"]]}\n", SHAPE),
        ('i', "{\"n\": 1, \"ok\": [[\"A\"], [], []]}\n", SHAPE),
        ('i', "{\"n\": 1, \"ok\": [[\"A\", 1], []]}\n", SHAPE),
    ];
    for (request, answer, refusal) in rows {
        let stand = Stand::new("links-refused", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let asked = Instant::now();
        let outcome = match request {
            'c' => links.cases(&text("x")).map(drop),
            'd' => links.definitions(&text("x")).map(drop),
            _ => links.identifiers(&texts(&["x", "y"])).map(drop),
        };
        let Err(failure) = outcome else {
            panic!("{answer:?} is refused");
        };
        let failure = sentence(&failure);
        assert!(
            failure.starts_with(refusal) && failure.ends_with(KILLED),
            "{answer:?}: {failure}"
        );
        assert!(asked.elapsed() < ENDING, "the module ends the child itself");
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// An answer of `file` whose step is neither half, that failed without its step or with a failure of
/// another shape, or whose texts have another shape, is refused.
#[test]
fn a_file_answer_without_its_half_is_refused() {
    for answer in [
        "{\"n\": 1, \"step\": \"other\", \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"step\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
        "{\"n\": 1, \"step\": \"read\", \"failed\": {\"kind\": \"exit\", \"class\": \"X\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": \"x\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": 1, \"masked\": \"x\"}}\n",
        "{\"n\": 1, \"ok\": {\"code\": \"x\", \"masked\": \"x\", \"more\": 1}}\n",
    ] {
        let stand = Stand::new("links-half", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let path = stand.scratch.0.join("root/a.rs");
        assert_eq!(
            links.file(&text("a.rs"), &path),
            Err(Failure(text(&format!("{SHAPE}{KILLED}")))),
            "{answer:?}"
        );
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A text that holds a high surrogate directly followed by a low one is refused before any byte of
/// its request is written, in each request, and the child is stopped; a lone surrogate of either
/// half goes out.
#[test]
fn a_request_with_a_surrogate_pair_is_refused_unwritten() {
    let pair = Text::from_code_points([0x61, 0xd83d, 0xde00]).expect("code points");
    let refusal = "a request to `python3` holds a surrogate pair, which its JSON would read as one \
                   character, so nothing was written";
    for request in ['d', 'i', 'c', 'f'] {
        let stand = Stand::new("links-pair", ANSWERS, &[LOADED]);
        let (mut links, pid, started) = stand.loaded();
        let outcome = match request {
            'd' => links.definitions(&pair).map(drop),
            'i' => links.identifiers(&[text("x"), pair.clone()]).map(drop),
            'c' => links.cases(&pair).map(drop),
            _ => links.file(&pair, &stand.scratch.0.join("a.rs")).map(drop),
        };
        let Err(failure) = outcome else {
            panic!("the pair is refused");
        };
        assert!(sentence(&failure).starts_with(refusal), "{failure}");
        assert!(gone(&pid, &started), "the child is reaped");
        assert!(
            !stand.scratch.0.join("request.1").exists(),
            "nothing was written"
        );
    }
    let lone = Text::from_code_points([0xde00, 0x61, 0xd83d]).expect("code points");
    let stand = Stand::new("links-lone", ANSWERS, &[LOADED, "{\"n\": 1, \"ok\": []}\n"]);
    let (mut links, ..) = stand.loaded();
    assert_eq!(links.cases(&lone), Ok(Ok(Vec::new())));
    assert_eq!(links.close(), Ok(()));
    assert_eq!(
        stand.read("request.1"),
        "{\"n\": 1, \"ask\": \"cases\", \"name\": \"\\ude00a\\ud83d\"}\n"
    );
}

/// A request the child does not read whole ends the child by the module's SIGKILL: at once where the
/// child answers after taking one byte of it, [`ENDING`] after the failed write where the child
/// closed its input and stays, and at the answer where the child closed its input and answers a
/// second later, which keeps the write's error first in the sentence.
#[test]
fn a_request_the_child_does_not_take_stops_and_reaps_the_child() {
    let closed = "/bin/cat \"$d/0\"\nexec 0<&-\nexec /bin/sleep 60\n";
    let early = "/bin/cat \"$d/0\"\n/bin/dd bs=1 count=1 of=/dev/null 2>/dev/null\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";
    let late =
        "/bin/cat \"$d/0\"\nexec 0<&-\n/bin/sleep 1\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";
    let before = "`python3` answered before its request was whole";
    let long = text(&varied(1 << 20));
    for (body, refusal, waits) in [
        (closed, UNWRITTEN.to_owned(), true),
        (early, before.to_owned(), false),
        (late, format!("{UNWRITTEN}; {before}"), false),
    ] {
        let stand = Stand::new("links-untaken", body, &[LOADED, "{\"n\": 1, \"ok\": []}\n"]);
        let (mut links, pid, started) = stand.loaded();
        let asked = Instant::now();
        assert_eq!(
            links.cases(&long),
            Err(Failure(text(&format!("{refusal}{KILLED}"))))
        );
        assert_eq!(asked.elapsed() >= ENDING, waits, "{refusal}");
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A child that closes its answers and stays running past [`ENDING`] is stopped by the module's
/// SIGKILL, and the sentence gives no status of the child's.
#[test]
fn a_child_that_closes_its_answers_and_stays_is_stopped_by_the_module() {
    let body = "/bin/cat \"$d/0\"\nIFS= read -r request\nexec 1>&-\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-stays", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!(
            "{CLOSED} and still ran 5 s after{KILLED}"
        ))))
    );
    assert!(asked.elapsed() >= ENDING, "the module waits out the bound");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// After a failed write, the grace counts from that write and not from the later end of the answers:
/// a child that closed its input, closes its answers 3 s later and stays is stopped by the module's
/// SIGKILL near [`ENDING`] after the write, where a grace from the answers' end would take 8 s.
#[test]
fn the_grace_after_a_failed_write_counts_from_the_write() {
    let body = "/bin/cat \"$d/0\"\nexec 0<&-\n/bin/sleep 3\nexec 1>&-\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-grace", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.cases(&text(&varied(1 << 20))),
        Err(Failure(text(&format!(
            "{UNWRITTEN}; {CLOSED} and still ran 5 s after that write{KILLED}"
        ))))
    );
    let elapsed = asked.elapsed();
    assert!(
        elapsed >= ENDING && elapsed < ENDING + std::time::Duration::from_secs(2),
        "{elapsed:?}"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A handle dropped without its close stops and reaps the child it holds, which reads nothing and
/// would stay for 60 s.
#[test]
fn a_dropped_handle_stops_and_reaps_its_child() {
    let stand = Stand::new(
        "links-drop",
        "/bin/cat \"$d/0\"\nexec /bin/sleep 60\n",
        &[LOADED],
    );
    let (links, pid, started) = stand.loaded();
    let dropped = Instant::now();
    drop(links);
    assert!(
        dropped.elapsed() < ENDING,
        "the module ends the child itself"
    );
    assert!(gone(&pid, &started), "the dropped child is reaped");
}

/// The close reads the answers to their end: a child that writes once its input closed is refused,
/// and reaped, where one that writes nothing closes clean.
#[test]
fn the_close_refuses_bytes_past_the_last_answer() {
    let body = format!("{ANSWERS}printf 'late\\n'\nexit 0\n");
    let stand = Stand::new("links-surplus", &body, &[LOADED]);
    let (links, pid, started) = stand.loaded();
    let Err(failure) = links.close() else {
        panic!("the surplus is refused");
    };
    assert!(
        sentence(&failure).starts_with("`python3` wrote past its last answer"),
        "{failure}"
    );
    assert!(gone(&pid, &started), "the child is reaped");
    let stand = Stand::new("links-clean", &format!("{ANSWERS}exit 0\n"), &[LOADED]);
    let (links, ..) = stand.loaded();
    assert_eq!(links.close(), Ok(()));
}
