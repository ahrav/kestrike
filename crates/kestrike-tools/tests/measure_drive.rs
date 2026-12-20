#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! The built tool `measure-drive` on a word list it refuses and on its help words: the exit
//! status of each run with what the run writes on its two streams.

use std::process::Command;

use crate::pre_push_checks::push::top;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The usage lines of the tool, which its text holds above a blank line.
const USAGE_LINES: &str = "\
usage: measure-drive plan --workload FILE --run RUN
       measure-drive dry --plan FILE --tape FILE --samples FILE
       measure-drive -h | --help
";

/// The exit status, standard output and standard error of the tool started with `words`.
fn ran(words: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("measure-drive").args(words);
    let output = command.output().expect("the binary starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// A usage fault exits 2 with standard output empty. Standard error holds the usage lines and
/// then the fault as its last line, with none of the rules that stand below the usage lines: a
/// run that writes the rules behind the fault, or ahead of it, is refused. `-h` and `--help`
/// beside another word are usage faults.
#[test]
fn a_usage_fault_writes_the_usage_lines_and_the_fault_last() {
    for (words, fault) in [
        (&[][..], "the word is missing"),
        (
            &["plans", "--workload", "w", "--run", "r1"],
            "unknown word \"plans\"",
        ),
        (&["plan", "--workload", "w"], "--run is missing"),
        (
            &["plan", "--workload", "w", "--run"],
            "\"--run\" takes a value",
        ),
        (&["plan", "-h"], "unknown argument \"-h\""),
        (&["--help", "plan"], "unknown word \"--help\""),
    ] {
        let expected = format!("{USAGE_LINES}measure-drive: {fault}\n");
        let read = (Some(2), String::new(), expected);
        assert_eq!(ran(words), read, "{words:?}");
    }
}

/// `-h` and `--help`, each as the one word, exit 0 with nothing on standard error and the whole
/// text on standard output: the usage lines, a blank line and the rules to their last sentence.
/// A text on standard error, an exit of 2 and the usage lines alone are each refused.
#[test]
fn help_as_the_one_word_prints_the_whole_text_and_exits_0() {
    for word in ["-h", "--help"] {
        let (status, out, err) = ran(&[word]);
        assert_eq!((status, err.as_str()), (Some(0), ""), "{word}");
        let rules = out.strip_prefix(USAGE_LINES);
        let rules = rules.and_then(|rules| rules.strip_prefix('\n'));
        let rules = rules.unwrap_or_else(|| panic!("{word}: {out}"));
        assert!(rules.starts_with("plan prints the measuring driver's plan"));
        assert!(rules.ends_with("and none of the text below that line.\n"));
    }
}
