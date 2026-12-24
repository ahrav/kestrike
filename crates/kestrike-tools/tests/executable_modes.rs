//! The test matches octal mode literals that carry an execute bit and inspects each function
//! independently. [`HELD`] lists exceptions to the `stand_in::executable` requirement.

#![cfg(target_os = "linux")]

use std::ops::Range;

use kestrike_tools::rust_tokens::{self, Bracket, Entry, Kind, Tokens};

/// Each row identifies an exception by source path and function name and gives its justification.
const HELD: &[(&str, &str, &str)] = &[
    (
        "src/chaos_contract/reads_tests.rs",
        "files_give_a_regular_file_its_mode_and_digests_and_each_ask_the_file_as_it_stands",
        "the case reads the file's mode and digest and starts nothing",
    ),
    (
        "src/guest_binder/check_tests.rs",
        "an_ignored_sigchld_is_refused_before_the_version_starts",
        "the arm that writes the file shows that the check stops before the stand-in starts",
    ),
    (
        "src/kani/replay_tests.rs",
        "with_launcher",
        "bash reads the launcher by its path, so no process executes the file",
    ),
    (
        "src/ownership_tests.rs",
        "executable",
        "the probe asks for execute access and starts nothing",
    ),
    (
        "src/paths_tests.rs",
        "a_mode_step_that_leaves_another_mode_is_refused_and_the_directory_removed",
        "the file takes a made directory's name, and the judgment refuses it as no directory",
    ),
    (
        "src/quint_check/run.rs",
        "write_new",
        "product code: the tool has one thread at this write, so no run of it meets a busy file",
    ),
    (
        "src/rc11/replay_tests.rs",
        "window",
        "the window case shows the busy start of a file its own process wrote",
    ),
    (
        "src/scan_barriers/command_tests.rs",
        "an_ignored_sigchld_is_refused_before_the_version_query_starts",
        "the arm that writes the file shows that the query stops before the stand-in starts",
    ),
    (
        "src/tools/baseline_executor/overlay.rs",
        "overlaid",
        "product code: the tool has one thread at this write, so no run of it meets a busy file",
    ),
    (
        "src/tools/measure_raw/run_tests.rs",
        "admitted_in",
        "the bytes are no program, and the case images the file into a sealed memory file",
    ),
    (
        "tests/measure/judge.rs",
        "each_arm_of_the_publication_states_both_names_as_it_leaves_them",
        "the mode goes to a later room's directory, which takes the name of an earlier room's file",
    ),
    (
        "tests/measure_raw.rs",
        "a_run_over_a_regular_file_leaves_its_files_and_prints_the_judge_s_lines",
        "the command starts its sealed memory copy of the tools file",
    ),
    (
        "tests/measure_raw.rs",
        "a_tools_file_the_command_s_user_may_not_execute_is_refused_with_no_file",
        "the command refuses the tools file and starts nothing",
    ),
    (
        "tests/measure_raw.rs",
        "both_steps_read_the_admitted_copies_whatever_the_given_files_then_hold",
        "the command starts its sealed memory copy of the tools file",
    ),
    (
        "tests/restart/writer.rs",
        "window",
        "the window case shows the busy start of a file its own process wrote",
    ),
    (
        "tests/rust_lane_plants/fixture.rs",
        "with_swaps",
        "the fixture holds the file open for its life, and the handoff role reads a copy",
    ),
];

const WRITER: &str = "write a file that a case starts through `stand_in::executable`, or list the \
                      function with its reason";

fn spelled<'a>(text: &'a str, entry: &Entry) -> &'a str {
    let spelled = &text[entry.range()];
    spelled.strip_prefix("r#").unwrap_or(spelled)
}

fn ident(text: &str, entry: &Entry, name: &str) -> bool {
    matches!(entry.kind(), Kind::Ident { .. }) && spelled(text, entry) == name
}

fn call(entries: &[Entry], at: usize) -> Option<usize> {
    let next = entries.get(at + 1)?;
    let list = matches!(
        next.kind(),
        Kind::Group {
            bracket: Bracket::Parenthesis,
            ..
        }
    );
    (list && next.group() == entries[at].group()).then_some(at + 1)
}

fn arguments(text: &str, tokens: &Tokens, list: usize) -> Vec<String> {
    let mut found = vec![String::new()];
    let direct = tokens
        .direct_entries(Some(list))
        .expect("the entry is a group");
    for (_, entry) in direct {
        if matches!(entry.kind(), Kind::Punct) && &text[entry.range()] == "," {
            found.push(String::new());
        } else if let Some(argument) = found.last_mut() {
            argument.extend(text[entry.range()].chars().filter(|c| !c.is_whitespace()));
        }
    }
    found
        .into_iter()
        .map(|argument| argument.trim_start_matches('&').to_owned())
        .collect()
}

fn earlier(text: &str, entries: &[Entry], at: usize) -> Vec<usize> {
    let group = entries[at].group();
    let first = group.map_or(0, |group| group + 1);
    (first..at)
        .rev()
        .filter(|&before| entries[before].group() == group)
        .take_while(|&before| ![";", ",", "=>"].contains(&&text[entries[before].range()]))
        .collect()
}

fn executable(literal: &str) -> bool {
    let digits: String = literal
        .strip_prefix("0o")
        .unwrap_or("")
        .chars()
        .filter(|digit| *digit != '_')
        .take_while(|digit| digit.is_digit(8))
        .collect();
    u32::from_str_radix(&digits, 8).is_ok_and(|mode| mode & 0o111 != 0)
}

fn functions<'a>(text: &'a str, entries: &[Entry]) -> Vec<(&'a str, Range<usize>)> {
    let starts: Vec<(usize, &str)> = (0..entries.len())
        .filter(|&at| ident(text, &entries[at], "fn"))
        .filter_map(|at| {
            let name = entries.get(at + 1)?;
            matches!(name.kind(), Kind::Ident { .. }).then(|| (at, spelled(text, name)))
        })
        .collect();
    let ends = starts
        .iter()
        .skip(1)
        .map(|(at, _)| *at)
        .chain([entries.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|((at, name), end)| (*name, *at..end))
        .collect()
}

fn names_a_mode(text: &str, tokens: &Tokens, at: usize) -> bool {
    call(tokens.entries(), at).is_some_and(|list| {
        let arguments = arguments(text, tokens, list);
        let one = arguments.iter().filter(|part| !part.is_empty()).count() == 1;
        one && executable(&arguments[0])
    })
}

fn identified(text: &str, tokens: &Tokens, range: Range<usize>) -> bool {
    let entries = tokens.entries();
    let named =
        |at: usize, names: &[&str]| names.iter().any(|name| ident(text, &entries[at], name));
    let stated = |at: usize, names: &[&str]| {
        let mut earlier = earlier(text, entries, at).into_iter();
        earlier.any(|before| named(before, names))
    };
    let modes: Vec<usize> = range
        .clone()
        .filter(|&at| named(at, &["from_mode", "set_mode", "mode"]))
        .filter(|&at| names_a_mode(text, tokens, at))
        .collect();
    let opened = |at: &usize| named(*at, &["mode"]) && stated(*at, &["OpenOptions", "options"]);
    if modes.iter().any(opened) {
        return true;
    }
    let values: Vec<usize> = modes
        .into_iter()
        .filter(|&at| !named(at, &["mode"]))
        .collect();
    let method = |at: usize| at > 0 && &text[entries[at - 1].range()] == ".";
    let bound: Vec<&str> = values
        .iter()
        .filter_map(|&at| {
            if named(at, &["set_mode"]) {
                return (at > 1 && method(at)).then(|| spelled(text, &entries[at - 2]));
            }
            let earlier = earlier(text, entries, at);
            let stated = earlier.iter().position(|&before| named(before, &["let"]))?;
            let name = earlier[..stated]
                .iter()
                .rev()
                .find(|&&after| !named(after, &["mut"]))?;
            Some(spelled(text, &entries[*name]))
        })
        .collect();
    let argument = |at: usize, nth: usize| {
        let list = call(entries, at)?;
        arguments(text, tokens, list).into_iter().nth(nth)
    };
    let written: Vec<String> = range
        .clone()
        .filter_map(|at| {
            let file = named(at, &["create"]) && !stated(at, &["DirBuilder"]);
            if named(at, &["write", "create_new"]) || file || named(at, &["open"]) && method(at) {
                argument(at, 0)
            } else if named(at, &["copy"]) {
                argument(at, 1)
            } else {
                None
            }
        })
        .collect();
    let moded = |at: usize| {
        let Some(list) = call(entries, at) else {
            return false;
        };
        let inside = entries[list].range();
        let last = arguments(text, tokens, list)
            .into_iter()
            .rfind(|part| !part.is_empty())
            .unwrap_or_default();
        let last = last.strip_suffix(".clone()").unwrap_or(&last);
        values
            .iter()
            .any(|&mode| inside.contains(&entries[mode].range().start))
            || bound.contains(&last)
    };
    range
        .filter(|&at| named(at, &["set_permissions"]) && moded(at))
        .any(|at| method(at) || argument(at, 0).is_some_and(|path| written.contains(&path)))
}

fn places(path: &str, text: &str) -> Vec<String> {
    if !(text.contains("0o") && text.contains("mode")) {
        return Vec::new();
    }
    let tokens = rust_tokens::read(text).unwrap_or_else(|refused| {
        panic!(
            "{path}: line {} does not lex: {}",
            refused.line(),
            refused.reason()
        )
    });
    let mut found: Vec<String> = functions(text, tokens.entries())
        .into_iter()
        .filter(|(_, range)| identified(text, &tokens, range.clone()))
        .map(|(name, _)| name.to_owned())
        .collect();
    found.sort();
    found.dedup();
    found
}

fn refusals(sources: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in sources {
        for name in places(path, text) {
            let held = HELD
                .iter()
                .any(|(file, function, _)| (*file, *function) == (path.as_str(), name.as_str()));
            if !held {
                found.push(format!(
                    "{path}: {name} gives a file it writes an executable mode; {WRITER}"
                ));
            }
        }
    }
    found
}

fn stale(sources: &[(String, String)]) -> Vec<String> {
    let stands = |file: &str, name: &str| {
        sources.iter().any(|(path, text)| {
            path == file && places(path, text).iter().any(|place| place == name)
        })
    };
    HELD.iter()
        .filter(|(file, name, _)| !stands(file, name))
        .map(|(file, name, _)| {
            format!("{file}: {name} is listed and gives no file it writes an executable mode")
        })
        .collect()
}

#[test]
fn a_function_that_gives_a_file_it_writes_an_executable_mode_is_listed_with_its_reason() {
    let sources = crate::git_starts::listed(&["src", "tests"], |_| true);
    assert!(
        sources
            .iter()
            .any(|(path, _)| path == "tests/restart/writer.rs"),
        "the listing holds the writer's window case"
    );
    assert_eq!(refusals(&sources), Vec::<String>::new());
    assert_eq!(stale(&sources), Vec::<String>::new());
    assert_eq!(
        stale(&[]).len(),
        HELD.len(),
        "each row is stale with no source"
    );
    for (file, name, reason) in HELD {
        assert!(!reason.is_empty(), "{file}: {name} is listed with a reason");
    }
    let planted = |path: &str, text: &str| refusals(&[(path.to_owned(), text.to_owned())]);
    let refused = |name: &str| {
        vec![format!(
            "tests/planted.rs: {name} gives a file it writes an executable mode; write a file \
             that a case starts through `stand_in::executable`, or list the function with its \
             reason"
        )]
    };
    for body in [
        "fs::write(&recorder, text).unwrap(); \
         fs::set_permissions(&recorder, fs::Permissions::from_mode(0o755)).unwrap();",
        "fs::write(&script, text).unwrap(); let mode = fs::Permissions::from_mode(0o755); \
         fs::set_permissions(&script, mode).unwrap();",
        "let mut file = File::create(&here).unwrap(); file.write_all(b\"x\").unwrap(); drop(file); \
         fs::set_permissions(&here, Permissions::from_mode(0o700)).unwrap();",
        "File::options().write(true).open(at(\"bin/cargo\")).unwrap(); \
         fs::set_permissions(at(\"bin/cargo\"), Permissions::from_mode(0o7_55)).unwrap();",
        "fs::copy(BINARY, cell.at(\"tools\")).unwrap(); \
         fs::set_permissions(cell.at(\"tools\"), Permissions::from_mode(0o500)).unwrap();",
        "let mut mode = status.permissions(); mode.set_mode(0o755); \
         File::create_new(&path).unwrap(); fs::set_permissions(&path, mode).unwrap();",
        "let file = held(); file.set_permissions(Permissions::from_mode(0o555)).unwrap();",
        "OpenOptions::new().write(true).create_new(true).mode(0o755).open(&path).unwrap();",
    ] {
        let text = format!("fn case() {{ {body} }}");
        assert_eq!(
            planted("tests/planted.rs", &text),
            refused("case"),
            "{body}"
        );
    }
    for body in [
        "DirBuilder::new().recursive(true).mode(0o700).create(&path).unwrap();",
        "let made = fs::DirBuilder::new().mode(0o755).create(&path); made.unwrap();",
        "match kind { 1 => OpenOptions::new().write(true).mode(0o600).open(&path).map(drop), \
         _ => DirBuilder::new().mode(0o700).create(&path) }.unwrap();",
        "let mut builder = fs::DirBuilder::new(); builder.mode(0o700).recursive(true);",
        "fs::write(&file, text).unwrap(); \
         fs::set_permissions(&file, Permissions::from_mode(0o600)).unwrap(); \
         fs::set_permissions(&above, Permissions::from_mode(0o700)).unwrap();",
        "fs::create_dir(&closed).unwrap(); fs::write(closed.join(\"f\"), b\"\").unwrap(); \
         fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();",
        "DirBuilder::new().mode(0o700).create(&witness).unwrap(); \
         fs::set_permissions(&witness, Permissions::from_mode(0o710)).unwrap();",
        "fs::write(&plain, text).unwrap(); \
         fs::set_permissions(&plain, Permissions::from_mode(0o644)).unwrap();",
        "fs::write(at(\"a\"), text).unwrap(); \
         fs::set_permissions(at(\"b\"), Permissions::from_mode(0o755)).unwrap();",
        "script(&program, text); \
         fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();",
        "let text = \"fs::write(&p, t); fs::set_permissions(&p, Permissions::from_mode(0o755));\";",
        "fs::write(&path, text).unwrap(); fs::set_permissions(&path, Permissions::from_mode(mode));",
    ] {
        let text = format!("fn case() {{ {body} }}");
        assert_eq!(
            planted("tests/planted.rs", &text),
            Vec::<String>::new(),
            "{body}"
        );
    }
    let apart = "fn one() { fs::write(&path, text).unwrap(); }\n\
                 fn two() { fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap(); }";
    assert_eq!(planted("tests/planted.rs", apart), Vec::<String>::new());
    let form = "fs::write(&here, text).unwrap(); \
                fs::set_permissions(&here, Permissions::from_mode(0o755)).unwrap();";
    let beside = format!("fn window() {{ {form} }}\nfn other() {{ {form} }}");
    assert_eq!(
        planted("tests/restart/writer.rs", &beside),
        [
            "tests/restart/writer.rs: other gives a file it writes an executable mode; write a \
             file that a case starts through `stand_in::executable`, or list the function with \
             its reason"
        ],
        "a listed function passes and its neighbour does not"
    );
}
