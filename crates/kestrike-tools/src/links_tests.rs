//! The cases start a stand-in `python3`, an `sh` script in a directory that is the whole `PATH`. It
//! writes its process id and its arguments beside itself, prints the file `0` as the load's answer and,
//! for request `k`, keeps the request in `request.k` and prints the file `k`, or exits 0 where no such
//! file stands; it sends no signal and prints nothing on standard error. A child is found gone by its
//! id together with its start time, field 22 of `/proc/<id>/stat`, or by the exit status that only the
//! module's own wait can give.

use std::fs;
use std::process::Stdio;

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
        start(&self.scratch.0.join("root"), &self.env, Stdio::null())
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

/// The child starts as `python3 -I -B -c <question> <root>`, and the question's text keeps its answers
/// off descriptor 1.
#[test]
fn the_start_passes_isolation_no_bytecode_the_question_and_the_root() {
    let stand = Stand::new("links-args", ANSWERS, &["{\"n\": 0, \"ok\": null}\n"]);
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
            "{\"n\": 0, \"ok\": null}\n",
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

/// A failed step is an answer of its kind, an `Exception`, a `SystemExit` or another type, a failed
/// step of a file names its half, and the child answers the next request.
#[test]
fn a_failed_step_of_each_kind_is_an_answer_and_the_child_answers_on() {
    let stand = Stand::new(
        "links-failed",
        ANSWERS,
        &[
            "{\"n\": 0, \"ok\": null}\n",
            "{\"n\": 1, \"failed\": {\"kind\": \"exception\", \"class\": \"ValueError\", \"text\": \"no module\"}}\n",
            "{\"n\": 2, \"failed\": {\"kind\": \"exit\", \"class\": \"SystemExit\", \"text\": \"0\"}}\n",
            "{\"n\": 3, \"failed\": {\"kind\": \"type\", \"class\": \"list\"}}\n",
            "{\"n\": 4, \"step\": \"read\", \"failed\": {\"kind\": \"exception\", \"class\": \"Refusal\", \"text\": \"a.rs:2 opens\"}}\n",
            "{\"n\": 5, \"step\": \"mask\", \"failed\": {\"kind\": \"type\", \"class\": \"NoneType\"}}\n",
            "{\"n\": 6, \"ok\": [[\"A\"]]}\n",
        ],
    );
    let (mut links, ..) = stand.loaded();
    assert_eq!(
        links.definitions(&text("x")),
        Ok(Err(Failed::Exception {
            class: text("ValueError"),
            text: text("no module"),
        }))
    );
    assert_eq!(
        links.identifiers(&texts(&["A"])),
        Ok(Err(Failed::Exit {
            class: text("SystemExit"),
            text: text("0"),
        }))
    );
    assert_eq!(
        links.cases(&text("Lifecycle.tla")),
        Ok(Err(Failed::Type {
            class: text("list"),
        }))
    );
    let path = stand.scratch.0.join("root/a.rs");
    assert_eq!(
        links.file(&text("a.rs"), &path),
        Ok(Err((
            Half::Read,
            Failed::Exception {
                class: text("Refusal"),
                text: text("a.rs:2 opens"),
            }
        )))
    );
    assert_eq!(
        links.file(&text("a.rs"), &path),
        Ok(Err((
            Half::Mask,
            Failed::Type {
                class: text("NoneType"),
            }
        )))
    );
    assert_eq!(
        links.identifiers(&texts(&["A"])),
        Ok(Ok(vec![texts(&["A"])]))
    );
    assert_eq!(links.close(), Ok(()));
}

/// A failed load of the runner or of the judge is the start's answer, after the child's exit; an exit
/// other than 0 after it is the child's failure, a status that only the module's wait gives.
#[test]
fn a_failed_load_of_the_runner_or_the_judge_is_the_answer_of_the_start() {
    for (file, status, outcome) in [
        ("tla/check.py", 0, None),
        ("scripts/judge-verus.py", 0, None),
        (
            "tla/check.py",
            3,
            Some("`python3` exited 3 once its input closed"),
        ),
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

/// With no `python3` on the `PATH` the start fails with one sentence and no child.
#[test]
fn no_python3_on_the_path_is_a_failed_start() {
    let scratch = Scratch::new("links-none");
    let env = vec![("PATH".into(), scratch.0.clone().into_os_string())];
    let Err(failure) = start(&scratch.0, &env, Stdio::null()) else {
        panic!("no child starts");
    };
    assert!(
        failure.0.to_str().is_some_and(|sentence| sentence
            .starts_with("`python3` cannot be started: No such file or directory")),
        "{failure}"
    );
}

/// A child that exits before its first answer is reaped, and the sentence gives its own status, which
/// only the module's wait reads.
#[test]
fn an_exit_before_the_first_answer_gives_the_status_of_the_child() {
    let stand = Stand::new("links-exit", "exit 4\n", &[]);
    assert_eq!(
        stand.start().map(drop),
        Err(Failure(text(
            "`python3` closed its answers before an answer was whole and exited 4"
        )))
    );
}

/// A child that closes its answers between two requests, or ends in the middle of an answer, gives
/// its own status; each later request repeats the sentence.
#[test]
fn answers_closed_between_requests_or_cut_in_the_middle_give_the_status_of_the_child() {
    let between = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nexit 5\n";
    let cut = "/bin/cat \"$d/0\"\nIFS= read -r request\n/bin/cat \"$d/1\"\nIFS= read -r request\n/bin/cat \"$d/2\"\nexit 0\n";
    let cases: [(&str, &[&str], &str); 2] = [
        (
            between,
            &["{\"n\": 0, \"ok\": null}\n", "{\"n\": 1, \"ok\": [[]]}\n"],
            "exited 5",
        ),
        (
            cut,
            &[
                "{\"n\": 0, \"ok\": null}\n",
                "{\"n\": 1, \"ok\": [[]]}\n",
                "{\"n\": 2, \"ok",
            ],
            "exited 0",
        ),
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
/// the module's SIGKILL, and the sentence says so; the held child was found before.
#[test]
fn a_refused_answer_stops_and_reaps_the_child() {
    let cases = [
        ("not json\n", "an answer of `python3` is no JSON: "),
        (
            "{\"n\": 1, \"ok\": 7}\n",
            "an answer of `python3` has another shape than its request reads",
        ),
        (
            "{\"n\": 1, \"ok\": [], \"step\": \"read\"}\n",
            "an answer of `python3` has another shape than its request reads",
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
        let body = format!("{ANSWERS}exec /bin/sleep 60\n");
        let stand = Stand::new(
            "links-refused",
            &body,
            &["{\"n\": 0, \"ok\": null}\n", answer],
        );
        let (mut links, pid, started) = stand.loaded();
        let Err(Failure(failure)) = links.identifiers(&[]) else {
            panic!("{answer:?} is refused");
        };
        let failure = failure.to_str().expect("the sentence is UTF-8").to_owned();
        assert!(
            failure.starts_with(sentence) && failure.ends_with(KILLED),
            "{failure}"
        );
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A request that the child does not read whole ends the child by the module's SIGKILL: at once where
/// it answered first, and [`ENDING`] after the failed write where it closed its input and stays.
#[test]
fn a_request_the_child_does_not_take_stops_and_reaps_the_child() {
    let closed = "/bin/cat \"$d/0\"\nexec 0<&-\nexec /bin/sleep 60\n";
    let early = "/bin/cat \"$d/0\" \"$d/1\"\nexec /bin/sleep 60\n";
    let long = text(&"x".repeat(1 << 20));
    for (body, sentence) in [
        (
            closed,
            "a request to `python3` cannot be written: Broken pipe",
        ),
        (early, "`python3` answered before its request was whole"),
    ] {
        let answers = ["{\"n\": 0, \"ok\": null}\n", "{\"n\": 1, \"ok\": [[]]}\n"];
        let stand = Stand::new("links-untaken", body, &answers);
        let (mut links, pid, started) = stand.loaded();
        let Err(Failure(failure)) = links.identifiers(std::slice::from_ref(&long)) else {
            panic!("the request is not taken");
        };
        let failure = failure.to_str().expect("the sentence is UTF-8").to_owned();
        assert!(
            failure.starts_with(sentence) && failure.ends_with(KILLED),
            "{failure}"
        );
        assert!(gone(&pid, &started), "the child is reaped");
    }
}

/// A child that closes its answers and stays running past [`ENDING`] is stopped by the module's
/// SIGKILL, and the sentence gives no status of the child's.
#[test]
fn a_child_that_closes_its_answers_and_stays_is_stopped_by_the_module() {
    let body = "/bin/cat \"$d/0\"\nIFS= read -r request\nexec 1>&-\nexec /bin/sleep 60\n";
    let stand = Stand::new("links-stays", body, &["{\"n\": 0, \"ok\": null}\n"]);
    let (mut links, pid, started) = stand.loaded();
    let asked = std::time::Instant::now();
    assert_eq!(
        links.cases(&text("x")),
        Err(Failure(text(&format!(
            "`python3` closed its answers before an answer was whole and still ran 5 s after{KILLED}"
        ))))
    );
    assert!(asked.elapsed() >= ENDING, "the module waits out the bound");
    assert!(gone(&pid, &started), "the child is reaped");
}

/// A handle dropped without its close stops and reaps the child it holds.
#[test]
fn a_dropped_handle_stops_and_reaps_its_child() {
    let body = format!("{ANSWERS}exec /bin/sleep 60\n");
    let stand = Stand::new("links-drop", &body, &["{\"n\": 0, \"ok\": null}\n"]);
    let (links, pid, started) = stand.loaded();
    assert!(!gone(&pid, &started), "the held child is found");
    drop(links);
    assert!(gone(&pid, &started), "the dropped child is reaped");
}
