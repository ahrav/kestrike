//! `sections` judges a libtest run by the sections of named executables. A section runs from a
//! `Running` line whose words name the executable to the next `Running` or `Doc-tests` line.
//! [`judged`] rejects a run containing a NUL byte and requires a section for each named executable,
//! exactly one complete passing result line in each section, a passing line of the `--positive` test,
//! and a passed test for each `--filter` prefix. A test passes for those two options where its line
//! `test NAME ... ok` stands in a section the judge reads: a line ahead of the first section, in a
//! section it does not read or among the doc-tests counts for neither. The judge reads a section by
//! the form of its `Running` line and holds no executable's name of its own: for `--lib` each section
//! whose line starts `Running unittests src/lib.rs (`, whichever library's executable that line
//! names, and for a `--test` each section whose `Running` line is not of the library's form and whose
//! executable's name is that of the test target; the kind of target is not read. Under `--lib` it
//! prints one `library` line
//! for each section in the library's form, so a run with the sections of two libraries gives two,
//! and a caller that needs one library holds the run to one such line. If the `--skipped`
//! text occurs anywhere in the run,
//! [`judged`] rejects the run. When the run fails the section check, `sections` exits 2 and writes one line to
//! standard error: `select-tests: <words>`.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::command::{STREAM_FAILED, answered, refusal_line, stopped, written};
use super::{executable_of, read, target_of};
use crate::args::{Kind, Opt, Prefixes, Reader, any};
use crate::classes::compiled;
use crate::text::{Text, text};

const USAGE: &str = concat!(
    "usage: select-tests sections [-h] --output OUTPUT [--lib] [--test TEST]\n",
    "                             [--positive ID] [--skipped TEXT] [--filter PREFIX]",
);

const HELP: &str = concat!(
    "usage: select-tests sections [-h] --output OUTPUT [--lib] [--test TEST]\n",
    "                             [--positive ID] [--skipped TEXT] [--filter PREFIX]\n\n",
    "Judge the run in OUTPUT by the sections of the executables Cargo's selection\n",
    "--lib and --test TEST builds: the library's, and the one of each TEST. Each\n",
    "needs a section, and each section exactly one complete passing result line\n",
    "with a count above zero. ID needs a passing line, TEXT occurs nowhere in the\n",
    "run, and each PREFIX starts a passed test. A test passes for ID and PREFIX in\n",
    "a section that --lib or a --test reads, and nowhere else. --lib reads each\n",
    "section whose line starts \"Running unittests src/lib.rs (\", whichever\n",
    "library that line names. --test and --filter may be given more than once.\n\n",
    "optional arguments:\n",
    "  -h, --help       show this help message and exit\n",
    "  --output OUTPUT\n",
    "  --lib\n",
    "  --test TEST\n",
    "  --positive ID\n",
    "  --skipped TEXT\n",
    "  --filter PREFIX\n",
);

const LIBRARY_LINE: &str = "Running unittests src/lib.rs (";

fn spelled(text: &Text) -> Result<(), String> {
    match text.to_str() {
        Some(text) if !text.is_empty() => Ok(()),
        _ => Err(format!("{} is no nonempty UTF-8 text", text.repr())),
    }
}

const fn value(names: &'static [&'static str], required: bool, check: crate::args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

const OPTIONS: [Opt; 7] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--output"], true, any),
    Opt {
        names: &["--lib"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--test"],
        kind: Kind::Repeated { check: spelled },
    },
    value(&["--positive"], false, spelled),
    value(&["--skipped"], false, spelled),
    Opt {
        names: &["--filter"],
        kind: Kind::Repeated { check: spelled },
    },
];

static PASSED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Atest result: ok\. [1-9][0-9]* passed; 0 failed; [0-9]+ ignored; [0-9]+ measured; [0-9]+ filtered out; finished in [0-9]+\.[0-9]+s\z",
    )
});

#[derive(Default)]
pub(super) struct Asked {
    pub library: bool,
    pub tests: Vec<String>,
    pub positive: Option<String>,
    pub skipped: Option<String>,
    pub filters: Vec<String>,
}

struct Section<'a> {
    name: String,
    path: Option<&'a str>,
    results: Vec<Option<&'a str>>,
}

pub(super) fn judged(run: &str, asked: &Asked) -> Result<Vec<String>, Text> {
    if run.contains('\0') {
        return Err(Text::from("the run holds a NUL byte"));
    }
    let library = usize::from(asked.library);
    let mut sections: Vec<Vec<Section>> = (0..library + asked.tests.len())
        .map(|_| Vec::new())
        .collect();
    let mut current = None;
    let mut passed = Vec::new();
    for piece in run.split_inclusive('\n') {
        let line = piece.strip_suffix('\n');
        let text = line.unwrap_or(piece);
        let header = text.trim();
        if header.starts_with("Running ") || header.starts_with("Doc-tests ") {
            let target = target_of(header).filter(|_| header.starts_with("Running "));
            let path = executable_of(header);
            current = if header.starts_with(LIBRARY_LINE) {
                asked.library.then_some(0)
            } else {
                asked
                    .tests
                    .iter()
                    .position(|test| target.as_deref() == Some(test.as_str()))
                    .map(|test| library + test)
            };
            if let Some(executable) = current {
                sections[executable].push(Section {
                    name: target.unwrap_or_default(),
                    path,
                    results: Vec::new(),
                });
            }
        } else if let Some(executable) = current
            && text.starts_with("test result:")
            && let Some(section) = sections[executable].last_mut()
        {
            section
                .results
                .push(line.filter(|line| PASSED.is_match(line)));
        }
        if current.is_some()
            && let Some(test) = line
                .and_then(|line| line.strip_prefix("test "))
                .and_then(|line| line.strip_suffix(" ... ok"))
        {
            passed.push(test);
        }
    }
    let names = asked
        .library
        .then_some("the library")
        .into_iter()
        .chain(asked.tests.iter().map(String::as_str));
    let mut lines = Vec::new();
    for (place, (asked_name, sections)) in names.zip(&sections).enumerate() {
        if sections.is_empty() {
            return Err(text!(
                "the run reported no passing test result of ",
                asked_name
            ));
        }
        for section in sections {
            let name = &section.name;
            let unpassed = || text!("the run reported no passing test result of ", name.as_str());
            if name.is_empty() {
                return Err(text!("the run names no executable of ", asked_name));
            }
            match section.results[..] {
                [Some(line)] => lines.push(format!("result {name} {line}")),
                [None] | [] => return Err(unpassed()),
                _ => {
                    return Err(text!(
                        "the run reported several test results in one section of ",
                        name.as_str(),
                        ", and one is required"
                    ));
                }
            }
            if asked.library && place == 0 {
                let Some(path) = section.path.filter(|path| !path.is_empty()) else {
                    return Err(text!("the run names no path of ", name.as_str()));
                };
                lines.push(format!("library {path}"));
            }
        }
    }
    if let Some(positive) = &asked.positive
        && !passed.contains(&positive.as_str())
    {
        return Err(text!(
            "the run holds no passing line for ",
            positive.as_str()
        ));
    }
    if let Some(skipped) = &asked.skipped
        && run.contains(skipped.as_str())
    {
        return Err(text!("the run executed ", skipped.as_str()));
    }
    for filter in &asked.filters {
        let count = passed
            .iter()
            .filter(|test| test.starts_with(filter.as_str()))
            .count();
        if count == 0 {
            return Err(text!(
                "the run passed no test that starts with the filter ",
                filter.as_str()
            ));
        }
        lines.push(format!("filter {filter} {count}"));
    }
    Ok(lines)
}

pub(super) fn command(args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let reader = Reader::new(
        "select-tests sections",
        USAGE,
        HELP,
        Prefixes::Select,
        &OPTIONS,
    );
    let values = match answered(reader.parse(args), out, err) {
        Ok(values) => values,
        Err(exit) => return exit,
    };
    let texts = |name: &str| -> Vec<String> {
        values
            .all(name)
            .iter()
            .filter_map(|value| value.to_str().map(str::to_owned))
            .collect()
    };
    let asked = Asked {
        library: !values.all("--lib").is_empty(),
        tests: texts("--test"),
        positive: texts("--positive").pop(),
        skipped: texts("--skipped").pop(),
        filters: texts("--filter"),
    };
    if !asked.library && asked.tests.is_empty() {
        return refusal_line(err, &Text::from("sections needs --lib or a --test"));
    }
    let path = values.get("--output").map_or(Path::new(""), Path::new);
    let run = match read(path) {
        Ok(run) => run,
        Err(error) => return stopped(err, &error),
    };
    let Some(run) = run.to_str() else {
        return refusal_line(
            err,
            &text!("the run in ", path.display().to_string(), " is no UTF-8"),
        );
    };
    match judged(run, &asked) {
        Ok(lines) => {
            let printed: String = lines.iter().map(|line| format!("{line}\n")).collect();
            written(out, &printed).map_or(STREAM_FAILED, |()| 0)
        }
        Err(words) => refusal_line(err, &words),
    }
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
