//! The cases start a stand-in `python3`, an `sh` script in a directory that is the whole `PATH`. It
//! writes its process id and its arguments beside itself, prints the file `0` as the load's answer and,
//! for request `k`, keeps the request in `request.k` and prints the file `k`, or exits 0 where no such
//! file stands; it sends no signal and prints nothing on standard error. A child is found gone by its
//! id together with its start time, field 22 of `/proc/<id>/stat`, or by the exit status that only the
//! module's own wait can give.

use std::fs;
use std::os::fd::OwnedFd;
use std::time::Instant;

use super::{Definitions, ENDING, Failed, Failure, Half, Links, Source, Started, start};
use crate::environ::Environ;
use crate::paths::tests::Scratch;
use crate::text::Text;

/// The stand-in's first lines: its id and its arguments, one a line, beside itself.
const PRELUDE: &str = r#"#!/bin/sh
d=${0%/*}
printf '%s\n' "$$" > "$d/pid" || exit 101
printf '%s\n' "$@" > "$d/args" || exit 101
"#;

/// The stand-in's answers, one file a request.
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
    /// of its number.
    fn new(label: &str, body: &str, answers: &[&str]) -> Self {
        let scratch = Scratch::new(label);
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

    /// `loaded` starts the child, which must load, and returns its handle with its id and start time,
    /// read while the handle holds it: the control arm of every check that it is gone.
    fn loaded(&self) -> (Links, String, String) {
        let Ok(Started::Loaded(links)) = self.start() else {
            panic!("the stand-in loads");
        };
        let pid = self.read("pid").trim().to_owned();
        let started = start_time(&pid).expect("the held child is found by its id");
        (links, pid, started)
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

/// `start_time` is field 22 of `/proc/<pid>/stat`, or `None` where no process has the id.
fn start_time(pid: &str) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_whitespace().nth(19).map(str::to_owned)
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

/// The child starts as `python3 -I -B -c <question> <root>` with the caller's environment as its
/// whole environment: the variable the case adds reaches it, and no variable of the test process does.
/// The question's text keeps its answers off descriptor 1.
#[test]
fn the_start_passes_isolation_no_bytecode_the_question_the_root_and_the_environment() {
    let body = format!("export -p > \"$d/env\" || exit 105\n{ANSWERS}");
    let mut stand = Stand::new("links-args", &body, &[LOADED]);
    stand
        .env
        .push(("KESTRIKE_LINKS_PROBE".into(), "given".into()));
    let (links, ..) = stand.loaded();
    assert_eq!(links.close(), Ok(()));
    let root = stand.scratch.0.join("root");
    assert_eq!(
        stand.read("args"),
        format!(
            "-I\n-B\n-c\n{}\n{}\n",
            super::question::QUESTION,
            root.display()
        )
    );
    assert!(super::question::QUESTION.contains("answers = os.dup(1)\nos.dup2(2, 1)\n"));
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
        .find(|name| !shell.contains(&name.as_str()))
        .expect("the test process holds a variable the shell does not set");
    assert!(
        !names.contains(&own.as_str()),
        "{own} stays in the test process"
    );
}

/// Each request goes out as one JSON line under its number, and each answer is read to its values, one
/// of several megabytes among them; the child is reaped at the close.
#[test]
fn each_request_is_answered_with_its_values() {
    let big = "x".repeat(3 << 20);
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
    let resolved = stand.scratch.0.join("root/src/a.rs");
    let Ok(Ok(Source { code, masked })) = links.file(&text("src/a.rs"), &resolved) else {
        panic!("the file's texts are read");
    };
    assert_eq!((code.len(), masked.len()), (3 << 20, (3 << 20) + 1));
    assert_eq!(
        links.definitions(&text("Init == 1")),
        Ok(Ok(Definitions {
            names: texts(&["Init"]),
            next: None,
        }))
    );
    assert!(!gone(&pid, &started), "the held child is found");
    assert_eq!(links.close(), Ok(()));
    assert!(gone(&pid, &started), "the closed child is reaped");
    let requests: Vec<String> = (1..=5)
        .map(|k| stand.read(&format!("request.{k}")))
        .collect();
    assert_eq!(
        requests,
        [
            "{\"n\": 1, \"ask\": \"definitions\", \"text\": \"Next == \\u00e9\"}\n".to_owned(),
            "{\"n\": 2, \"ask\": \"identifiers\", \"texts\": [\"Init\", \"\", \"B C\"]}\n"
                .to_owned(),
            "{\"n\": 3, \"ask\": \"cases\", \"name\": \"Lifecycle.tla\"}\n".to_owned(),
            format!(
                "{{\"n\": 4, \"ask\": \"file\", \"cited\": \"src/a.rs\", \"resolved\": \"{}\"}}\n",
                resolved.display()
            ),
            "{\"n\": 5, \"ask\": \"definitions\", \"text\": \"Init == 1\"}\n".to_owned(),
        ]
    );
}

/// A request of a megabyte, more than a pipe holds, reaches a child that reads it whole before it
/// answers, while the module reads the answers.
#[test]
fn a_request_longer_than_a_pipe_reaches_the_child_whole() {
    let body = "/bin/cat \"$d/0\"\n/usr/bin/head -n 1 > \"$d/request.1\" || exit 106\n/bin/cat \"$d/1\"\nexit 0\n";
    let stand = Stand::new("links-long", body, &[LOADED, "{\"n\": 1, \"ok\": [[]]}\n"]);
    let (mut links, ..) = stand.loaded();
    let long = "y".repeat(1 << 20);
    assert_eq!(links.identifiers(&[text(&long)]), Ok(Ok(vec![Vec::new()])));
    assert_eq!(links.close(), Ok(()));
    assert_eq!(
        stand.read("request.1"),
        format!("{{\"n\": 1, \"ask\": \"identifiers\", \"texts\": [\"{long}\"]}}\n")
    );
}

/// A failed step is an answer of its kind, an `Exception`, a `SystemExit` or another type; the `cases`
/// step gives a coverage name that is no text as the `TypeError` it raises; a failed step of a file
/// names its half; and the child answers the next request.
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
            "{\"n\": 7, \"ok\": [[\"A\"]]}\n",
        ],
    );
    let (mut links, ..) = stand.loaded();
    let raised = |class: &str, error: &str| Failed::Exception {
        class: text(class),
        text: text(error),
    };
    assert_eq!(
        links.definitions(&text("x")),
        Ok(Err(raised("AttributeError", "no definitions")))
    );
    assert_eq!(
        links.identifiers(&texts(&["A"])),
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
        links.identifiers(&texts(&["A"])),
        Ok(Ok(vec![texts(&["A"])]))
    );
    assert_eq!(links.close(), Ok(()));
}

/// A failed load of the runner or of the judge is the start's answer, after the child's exit; an exit
/// other than 0 after it is the child's failure, a status that only the module's wait gives, and the
/// sentence keeps the load's file and error.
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
    }
}

/// A load's answer of another number or shape is refused, and the module's SIGKILL ends the child,
/// which reads nothing and would stay for 60 s.
#[test]
fn a_refused_load_answer_stops_and_reaps_the_child() {
    for (answer, sentence) in [
        (
            "{\"n\": 1, \"ok\": null}\n",
            "an answer of `python3` has another number than its request's",
        ),
        (
            "{\"n\": 0, \"ok\": 1}\n",
            "an answer of `python3` has another shape than its request reads",
        ),
        (
            "{\"n\": 0, \"failed\": {\"file\": \"x.py\", \"text\": \"t\"}}\n",
            "an answer of `python3` has another shape than its request reads",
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
        failure.0.to_str().is_some_and(|sentence| sentence
            .starts_with("`python3` cannot be started: No such file or directory")),
        "{failure}"
    );
}

/// A child that ends with a status of its own gives that status, which only the module's wait reads:
/// before its first answer, and after it closed its input while a request of a megabyte was being
/// written to it, whether the write or the read meets its end first.
#[test]
fn a_child_that_ends_on_its_own_gives_its_status() {
    let stand = Stand::new("links-exit", "exit 4\n", &[]);
    assert_eq!(
        stand.start().map(drop),
        Err(Failure(text(
            "`python3` closed its answers before an answer was whole and exited 4"
        )))
    );
    let stand = Stand::new(
        "links-exit-input",
        "/bin/cat \"$d/0\"\nexec 0<&-\nexit 6\n",
        &[LOADED],
    );
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.identifiers(&[text(&"x".repeat(1 << 20))]),
        Err(Failure(text(
            "`python3` closed its answers before an answer was whole and exited 6"
        )))
    );
    assert!(
        asked.elapsed() < ENDING,
        "the child's own exit ends the wait"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A child that closes its answers between two requests, or ends in the middle of an answer, gives
/// its own status; each later request and the close repeat the sentence.
#[test]
fn answers_closed_between_requests_or_cut_in_the_middle_give_the_status_of_the_child() {
    let between = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexit 5\n";
    let cut = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nIFS= read -r request\n/bin/cat \"$d/2\"\nexit 0\n";
    let one = "{\"n\": 1, \"ok\": [[]]}\n";
    let cases: [(&str, &[&str], &str); 2] = [
        (between, &[LOADED, one], "exited 5"),
        (cut, &[LOADED, one, "{\"n\": 2, \"ok"], "exited 0"),
    ];
    for (body, answers, ending) in cases {
        let stand = Stand::new("links-closed", body, answers);
        let (mut links, pid, started) = stand.loaded();
        assert_eq!(links.identifiers(&texts(&["x"])), Ok(Ok(vec![Vec::new()])));
        let sentence = Failure(text(&format!(
            "`python3` closed its answers before an answer was whole and {ending}"
        )));
        assert_eq!(links.identifiers(&texts(&["x"])), Err(sentence.clone()));
        assert!(gone(&pid, &started), "the child is reaped");
        assert_eq!(links.cases(&text("x")), Err(sentence.clone()));
        assert_eq!(links.close(), Err(sentence));
    }
}

/// An answer that is no JSON, has another shape or another number, or comes twice, ends the child by
/// the module's SIGKILL, well inside [`ENDING`], and the sentence says so; the child, which reads
/// nothing more and would stay for 60 s, was found while the handle held it.
#[test]
fn a_refused_answer_stops_and_reaps_the_child() {
    let shape = "an answer of `python3` has another shape than its request reads";
    let cases = [
        ("not json\n", "an answer of `python3` is no JSON: "),
        (
            "{\"n\": 1, \"ok\": [], \"ok\": []}\n",
            "an answer of `python3` is no JSON: ",
        ),
        ("{\"n\": 1, \"ok\": 7}\n", shape),
        ("{\"n\": 1}\n", shape),
        ("{\"n\": \"1\", \"ok\": []}\n", shape),
        ("{\"n\": 1, \"ok\": [], \"step\": \"read\"}\n", shape),
        (
            "{\"n\": 1, \"ok\": [], \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
            shape,
        ),
        (
            "{\"n\": 1, \"failed\": {\"kind\": \"type\", \"class\": \"list\", \"text\": \"\"}}\n",
            shape,
        ),
        (
            "{\"n\": 1, \"failed\": {\"kind\": \"other\", \"class\": \"X\", \"text\": \"\"}}\n",
            shape,
        ),
        (
            "{\"n\": 2, \"ok\": []}\n",
            "an answer of `python3` has another number than its request's",
        ),
        (
            "{\"n\": 1, \"ok\": []}\n{\"n\": 2, \"ok\": []}\n",
            "`python3` wrote more than one answer to a request",
        ),
    ];
    for (answer, sentence) in cases {
        let stand = Stand::new("links-refused", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let asked = Instant::now();
        let Err(Failure(failure)) = links.identifiers(&[]) else {
            panic!("{answer:?} is refused");
        };
        let failure = failure.to_str().expect("the sentence is UTF-8").to_owned();
        assert!(
            failure.starts_with(sentence) && failure.ends_with(KILLED),
            "{failure}"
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
    ] {
        let stand = Stand::new("links-half", ONE_THEN_STAY, &[LOADED, answer]);
        let (mut links, pid, started) = stand.loaded();
        let path = stand.scratch.0.join("root/a.rs");
        assert_eq!(
            links.file(&text("a.rs"), &path),
            Err(Failure(text(&format!(
                "an answer of `python3` has another shape than its request reads{KILLED}"
            ))))
        );
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A request the child does not read whole ends the child by the module's SIGKILL: at once where the
/// child answers after taking one byte of it, and [`ENDING`] after the failed write where the child
/// closed its input and stays.
#[test]
fn a_request_the_child_does_not_take_stops_and_reaps_the_child() {
    let closed = "/bin/cat \"$d/0\"\nexec 0<&-\nexec /bin/sleep 60\n";
    let early = "/bin/cat \"$d/0\"\n/bin/dd bs=1 count=1 of=/dev/null 2>/dev/null\n/bin/cat \"$d/1\"\nexec /bin/sleep 60\n";
    let long = text(&"x".repeat(1 << 20));
    for (body, sentence, waits) in [
        (
            closed,
            "a request to `python3` cannot be written: Broken pipe",
            true,
        ),
        (
            early,
            "`python3` answered before its request was whole",
            false,
        ),
    ] {
        let stand = Stand::new(
            "links-untaken",
            body,
            &[LOADED, "{\"n\": 1, \"ok\": [[]]}\n"],
        );
        let (mut links, pid, started) = stand.loaded();
        let asked = Instant::now();
        let Err(Failure(failure)) = links.identifiers(std::slice::from_ref(&long)) else {
            panic!("the request is not taken");
        };
        let failure = failure.to_str().expect("the sentence is UTF-8").to_owned();
        assert!(
            failure.starts_with(sentence) && failure.ends_with(KILLED),
            "{failure}"
        );
        assert_eq!(asked.elapsed() >= ENDING, waits, "{sentence}");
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
            "`python3` closed its answers before an answer was whole and still ran 5 s after{KILLED}"
        ))))
    );
    assert!(asked.elapsed() >= ENDING, "the module waits out the bound");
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
    assert!(!gone(&pid, &started), "the held child is found");
    let dropped = Instant::now();
    drop(links);
    assert!(
        dropped.elapsed() < ENDING,
        "the module ends the child itself"
    );
    assert!(gone(&pid, &started), "the dropped child is reaped");
}

/// After a failed write, the grace counts from that write and not from the later end of the answers:
/// a child that closed its input, closes its answers 3 s later and stays is stopped by the module's
/// SIGKILL near [`ENDING`] after the write.
#[test]
fn the_grace_after_a_failed_write_counts_from_the_write() {
    let body = "/bin/cat \"$d/0\"\nexec 0<&-\n/bin/sleep 3\nexec 1>&-\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-grace", body, &[LOADED]);
    let (mut links, pid, started) = stand.loaded();
    let asked = Instant::now();
    assert_eq!(
        links.identifiers(&[text(&"x".repeat(1 << 20))]),
        Err(Failure(text(&format!(
            "`python3` closed its answers before an answer was whole and still ran 5 s after{KILLED}"
        ))))
    );
    let elapsed = asked.elapsed();
    assert!(
        elapsed >= ENDING && elapsed < ENDING + std::time::Duration::from_secs(2),
        "{elapsed:?}"
    );
    assert!(gone(&pid, &started), "the child is reaped");
}
