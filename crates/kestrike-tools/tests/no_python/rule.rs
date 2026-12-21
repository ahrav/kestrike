//! The rule's functions on lines, paths and findings they are given.

use kestrike_tools::tools::no_python::{
    Finding, LEFT, LEFT_PATH, faults, findings, gained, launches, listed, scanned, sourced, starts,
};

#[test]
fn a_line_starts_an_interpreter_where_it_holds_the_word() {
    for line in [
        "python",
        "python3 -c 'print(1)'",
        "  x=$(python3.12 -m venv v)",
        "exec /usr/bin/env python3 \"$0\"",
        "\t\"${PYTHON:-python3}\" tool",
        "run: python -m pip install x",
        "/usr/bin/python2.7 a",
        "a | python3",
        "see a python.",
        "python3.13t -m venv v",
        "python3t x",
        "tool --python",
        "(python)",
        "x=\"python3\"",
    ] {
        assert!(starts(line.as_bytes()), "{line:?}");
    }
    for line in [
        "",
        "# python3 is gone",
        "  \t# run python",
        "uses: actions/setup-python@v5",
        "bash scripts/tool.sh python-rise --base HEAD",
        "pythonic",
        "python_path=1",
        "cpython3 x",
        "my.python x",
        "x_python3",
        "python.org",
        ".python-version",
        "python3-devel",
        "my-python",
        "python3x",
        "python3.13tx",
        "python2to3",
        "pythont x",
        "python3.t",
        "PYTHON3 x",
    ] {
        assert!(!starts(line.as_bytes()), "{line:?}");
    }
}

#[test]
fn the_rule_reads_the_lines_of_shell_files_scripts_workflows_makefiles_and_scripts_entries() {
    for (path, first) in [
        ("a/b.sh", ""),
        ("tool", "#!/bin/sh"),
        ("notes.txt", "#! /usr/bin/env bash"),
        (".github/workflows/ci.yml", "name: ci"),
        (".github/actions/a/action.yaml", ""),
        ("Makefile", "all:"),
        ("sub/GNUmakefile", ""),
        ("sub/makefile", ""),
        ("rules.mk", ""),
        ("scripts/run", "set -e"),
        ("scripts/sub/list.txt", ""),
    ] {
        assert!(scanned(path.as_bytes(), first.as_bytes()), "{path}");
    }
    for (path, first) in [
        ("src/lib.rs", "#![allow(dead_code)]"),
        ("src/lib.rs", "#!"),
        ("docs/ci.yml", "name: ci"),
        ("README.md", "python3 x"),
        ("scripts/test-registry.json", "{"),
        ("scripts/held/records.jsonl", "{}"),
        ("xscripts/run", ""),
        ("a.sh/b", ""),
    ] {
        assert!(!scanned(path.as_bytes(), first.as_bytes()), "{path}");
    }
}

#[test]
fn a_path_is_a_python_file_s_by_its_ending_in_any_case() {
    for path in [
        "a.py", "d/b.pyi", "c.pyw", "n.ipynb", "A.PY", "d/x.Py", "x.IPYNB",
    ] {
        let named = vec![Finding::Named(path.as_bytes().to_vec())];
        assert_eq!(findings(path.as_bytes(), None), named, "{path}: a link");
        assert_eq!(findings(path.as_bytes(), Some(b"x = 1\n")), named, "{path}");
    }
    for path in [
        "a.pyc",
        "py",
        "a.py.txt",
        "d.py/x",
        "a.pyx",
        "apy",
        "a.ipynb.json",
    ] {
        assert_eq!(findings(path.as_bytes(), Some(b"x = 1\n")), [], "{path}");
    }
}

#[test]
fn a_first_line_names_an_interpreter_in_a_script_alone() {
    for first in [
        "#!/usr/bin/env python3",
        "#! /usr/bin/python",
        "#!/opt/PyPy/bin/Python3.11 -u",
        "#!/bin/sh python",
    ] {
        let held = format!("{first}\nx\n");
        let found = findings(b"bin/run", Some(held.as_bytes()));
        assert!(
            found.contains(&Finding::Interpreter(b"bin/run".to_vec())),
            "{first}: {found:?}"
        );
    }
    for held in [
        "#!/bin/sh\necho python is absent\n",
        "#![python]\n",
        "#!\npython\n",
        "python\n",
        "\n#!/usr/bin/env python3\n",
    ] {
        let found = findings(b"bin/run", Some(held.as_bytes()));
        assert!(
            !found.contains(&Finding::Interpreter(b"bin/run".to_vec())),
            "{held:?}: {found:?}"
        );
    }
    assert_eq!(findings(b"bin/run", None), []);
}

#[test]
fn each_starting_line_of_a_scanned_file_is_a_finding_and_no_line_of_another_file() {
    let held = b"#!/bin/sh\npython3 a\n# python3 b\n  env python3 c";
    let line = |text: &str| Finding::Starts(b"run".to_vec(), text.as_bytes().to_vec());
    assert_eq!(
        findings(b"run", Some(held)),
        [
            line("python3 a"),
            line("  env python3 c"),
            Finding::Shell(b"run".to_vec())
        ]
    );
    assert_eq!(findings(b"notes.md", Some(b"python3 a\n")), []);
    // A shell script names no interpreter in its first line and starts the free-threaded one.
    let threaded = b"#!/bin/sh\nexec python3.13t -m tool\n";
    assert_eq!(
        findings(b"tools/run.sh", Some(threaded)),
        [
            Finding::Starts(
                b"tools/run.sh".to_vec(),
                b"exec python3.13t -m tool".to_vec()
            ),
            Finding::Shell(b"tools/run.sh".to_vec())
        ]
    );
    assert_eq!(
        findings(b"run.sh", None),
        [Finding::Shell(b"run.sh".to_vec())]
    );
}

#[test]
fn a_file_is_a_shell_file_by_its_path_or_by_a_piece_of_its_first_line() {
    for (path, held, shell) in [
        ("a.sh", "", true),
        ("a.sh", "python3 a.py\n# python3\npython3\n", true),
        ("tools/run", "#!/bin/sh\npython3 a.py\n", true),
        ("tools/run", "#!/usr/bin/env bash\n", true),
        ("tools/run", "#! /usr/bin/env -S bash -e\n", true),
        ("tools/run", "#!/usr/bin/env -i PATH=/bin dash\n", true),
        ("tools/run", "#!/bin/zsh -f\r\n", true),
        ("tools/run", "#!/bin/sh", true),
        ("tools/run", "#!/usr/bin/env 'bash'\n", true),
        ("tools/run", "#!/usr/bin/env -S FOO='a b' bash\n", true),
        ("tools/run", "#!/usr/bin/env -S ruby --with-ksh=yes\n", true),
        ("tools/run", "#!/opt/zsh/bin/tool\n", true),
        ("tools/run", "#!/usr/bin/env -iSbash\npython3 a.py\n", true),
        ("tools/run", "#!/usr/bin/wish\n", true),
        ("tools/run", "#!/usr/bin/env -S ruby --flush\n", true),
        ("tools/run", "#!/usr/bin/env -S-i bash\n", true),
        (
            "tools/run",
            "#!/usr/bin/env --split-string='bash' -e\n",
            true,
        ),
        ("tools/run", "#!/usr/bin/env -u ENV sh\n", true),
        ("tools/run", "#!/usr/bin/env --chdir /tmp dash\n", true),
        ("tools/run", "#!/usr/bin/env -Sbash -e\n", true),
        ("tools/run", "#!/usr/bin/env -C sh perl\n", true),
        ("tools/run", "#!/bin/SH\n", false),
        ("tools/run", "#!/usr/share/shed/tool\n", false),
        ("tools/run", "#!/usr/bin/python3\nimport os\n", false),
        ("tools/run", "#!/usr/bin/env --split-string=\n", false),
        ("tools/run", "#!/usr/bin/env -S\n", false),
        ("tools/run", "#!/usr/bin/perl\nsystem('sh a');\n", false),
        ("tools/run", "#!/usr/bin/env node\n", false),
        ("tools/run", "#! \nsh a\n", false),
        ("tools/run", "#!\nsh a\n", false),
        (
            "src/lib.rs",
            "#![allow(dead_code)]\nconst A: &str = \"sh\";\n",
            false,
        ),
        ("src/lib.rs", "#! [cfg(feature = \"sh\")]\n", false),
        ("tools/run", "#!/bin/shell\n", false),
        ("tools/run", "\n#!/bin/sh\n", false),
        ("tools/run", " #!/bin/sh\n", false),
        ("tools/run", "sh a\n", false),
        ("a.sh.txt", "sh a\n", false),
    ] {
        let found = findings(path.as_bytes(), Some(held.as_bytes()));
        assert_eq!(
            found.contains(&Finding::Shell(path.as_bytes().to_vec())),
            shell,
            "{path} {held:?}"
        );
    }
    assert_eq!(findings(b"tools/run", None), []);
}

fn starting(path: &str, line: &str) -> Finding {
    Finding::Starts(path.as_bytes().to_vec(), line.as_bytes().to_vec())
}

/// The lines of a Rust source around `line`, which is the second of three.
fn source(line: &str) -> Vec<u8> {
    format!("fn run() {{\n{line}\n}}\n").into_bytes()
}

/// A rule that reads no line of a Rust source finds nothing here.
#[test]
fn a_rust_source_that_starts_an_interpreter_through_command_new_is_a_finding() {
    let path = "crates/demo/src/run.rs";
    for line in [
        "    let mut command = Command::new(\"python3\");",
        "    let version = std::process::Command::new( \"/usr/bin/python3.12\")",
    ] {
        assert_eq!(
            findings(path.as_bytes(), Some(&source(line))),
            [starting(path, line)],
            "{line}"
        );
    }
}

/// A rule that reads no line of a Rust source finds nothing here.
#[test]
fn a_rust_source_that_holds_a_script_of_an_interpreter_as_a_literal_is_a_finding() {
    let path = "crates/demo/tests/stand_in.rs";
    for line in [
        "const CONTROLLER: &str = \"#!/usr/bin/env python3\\nimport os\\n\";",
        "    let text = r#\"#!/opt/PyPy/bin/Python3.11 -u",
    ] {
        assert_eq!(
            findings(path.as_bytes(), Some(&source(line))),
            [starting(path, line)],
            "{line}"
        );
    }
}

/// A rule that reads no line of a Rust source finds nothing here. The second line is a stand-in
/// that starts the interpreter by its path outside the `PATH`, so a recording file on the
/// `PATH` sees no start of it.
#[test]
fn a_rust_source_that_holds_a_launcher_s_exec_of_an_interpreter_is_a_finding() {
    let path = "crates/demo/tests/launcher.rs";
    for line in [
        "const STUB: &str = \"name=$1\\nshift\\nexec python3 \\\"tools/$name\\\" \\\"$@\\\"\\n\";",
        "            \"#!/bin/sh\\n: > {} && cd {} && exec /usr/bin/python3 \\\"$@\\\"\\n\",",
        "    let text = \"#!/bin/sh\\nexec /usr/bin/env python3 \\\"$0\\\"\\n\";",
    ] {
        assert_eq!(
            findings(path.as_bytes(), Some(&source(line))),
            [starting(path, line)],
            "{line}"
        );
    }
}

#[test]
fn a_line_of_a_rust_source_starts_an_interpreter_by_one_of_three_forms_alone() {
    for line in [
        "Command::new(\"python\")",
        "let child = Command::new(\"python3\").arg(\"-c\").spawn();",
        "Command::new(\t\"venv/bin/python3.13t\")",
        "Command::new(\"/opt/my tools/python3\")",
        // An escaped quote ends no literal, and a raw literal is a literal.
        "Command::new(\"/opt/a\\\"b/python3\")",
        "Command::new(r\"python3\")",
        "Command::new(r#\"/usr/bin/python3\"#)",
        // The form reads `Command::new` at the end of a longer name.
        "RecordedCommand::new(\"python3\")",
        "\"#!/usr/bin/python\"",
        "\"#!/usr/bin/env python3\\n\"",
        "b\"#! /usr/bin/env PYTHON3\\n\"",
        "exec python3",
        "\"exec python3\"",
        "\"exec python3\\n\"",
        "\"exec\tpython3.12 -m venv v\"",
        "\"exec  \tpython3 x\"",
        "\"pyenv python3 tool\"",
        "\"$(env python3 -c 'print(1)')\"",
        "\"\\nexec python3 x\"",
        "\"exec {}/python3 \\\"$@\\\"\"",
        // The executable is one shell word: a byte that ends the word ends the name's run.
        "exec python3</dev/null",
        "\"env python3\\n/bin/true\"",
        ".arg(\"exec python3\").current_dir(\"/tmp\")",
        "exec /usr/bin/python3>/tmp/out",
        "x(); // then Command::new(\"python3\")",
    ] {
        assert!(launches(line.as_bytes()), "{line:?}");
    }
    for line in [
        "",
        // A module's name, a path that a call joins and a recorded argument word.
        "mod python;",
        "use crate::python::lines;",
        "let stand_in = bin.join(\"python3\");",
        "Command::new(bin.join(\"python3\"))",
        "const START: [&str; 4] = [\"python3\", \"-I\", \"-B\", SCRIPT];",
        ".args([\"-c\", \"python3\"])",
        // A guard's text names the word only behind its first line.
        "const GUARD: &str = \"#!/bin/sh\\n: > \\\"$0.python-started\\\"\\nexit 126\\n\";",
        // A comment line, also behind blanks.
        "// Command::new(\"python3\") starts the host's interpreter",
        " \t/// exec python3 \"$@\"",
        // A name that a constant, a format argument or a shell variable fills.
        "Command::new(PYTHON)",
        "\"exec {python} \\\"$@\\\"\"",
        "\"exec \\\"$PYTHON\\\" tool\"",
        // `Command::new` inside a literal, and another program with the word as an argument.
        "\"let child = Command::new(\\\"python3\\\");\"",
        "Command::new(\"/bin/sh\").arg(\"-c\").arg(\"python3\")",
        "Command::new(\"python3-config\")",
        "Command::new(\"pythonw\")",
        "Command::new(\"python3 x\")",
        // A script line behind an escaped quote stands inside another literal.
        "\"expected \\\"#!/usr/bin/python3\\\"\"",
        // A redirection's target, an assignment, an option's value and a quoted path are no
        // executable's word.
        "exec cat>/tmp/python3",
        "env TOOL=/opt/python3 true",
        "env --chdir=/tmp/python3 pwd",
        "exec \"/usr/bin/python3\"",
        // An option of `env` ahead of the path, a method, a path literal and a longer word.
        "\"env -i /usr/bin/python3 tool\"",
        "command.exec()",
        "let error = command.exec(); // python",
        "PathBuf::from(\"venv/python3\")",
        "\"exec pythonic\"",
        "\"execute python3\"",
        "\"env python_path=1 tool\"",
        // A name followed by an argument, and the word with no form around it: a shell text
        // that calls the file by its bare name or by its path, with neither `exec` nor `env`.
        "\"python3 -c 'print(1)'\"",
        "\"#!/bin/sh\\n/opt/scratch/python3 \\\"$@\\\"\\n\"",
        "\"python3\"",
        "\"#!/bin/sh\"",
        "\"#!\" python",
        // A literal whose `#!` opens a Rust attribute, or that no word follows, is no script.
        "assert_eq!(first, b\"#![python]\");",
        "let text = \"#! [allow(python_style)]\";",
        "\"#![tools]/bin/python3\"",
        "\"#!\\npython3 tool\"",
    ] {
        assert!(!launches(line.as_bytes()), "{line:?}");
    }
}

#[test]
fn the_rule_reads_the_forms_in_a_rust_source_outside_its_own_two_directories() {
    for path in [
        "src/lib.rs",
        "crates/kestrike-tools/tests/pre_push_checks/push.rs",
        "crates/kestrike-tools/src/tools/no_python.rs",
        "crates/kestrike-tools/tests/no_python.rs",
        "vendor/crates/kestrike-tools/tests/no_python/rule.rs",
        "build.rs",
    ] {
        assert!(sourced(path.as_bytes()), "{path}");
    }
    for path in [
        "crates/kestrike-tools/src/tools/no_python/left.rs",
        "crates/kestrike-tools/src/tools/no_python/rule.rs",
        "crates/kestrike-tools/tests/no_python/rule.rs",
        "crates/kestrike-tools/tests/no_python/deep/case.rs",
        "src/lib.RS",
        "src/lib.rs.txt",
        "src/lib.rs/notes",
        "docs/rs",
    ] {
        assert!(!sourced(path.as_bytes()), "{path}");
    }
    // A source of the rule's own directories holds the forms as text, and its lines are unread.
    let own = "crates/kestrike-tools/tests/no_python/rule.rs";
    let line = "    let mut command = Command::new(\"python3\");";
    assert_eq!(findings(own.as_bytes(), Some(&source(line))), []);
    // The whole-word reading of a shell file is not the reading of a Rust source.
    let words = "    let line = \"python3 -c 'print(1)'\";";
    assert_eq!(findings(b"src/lib.rs", Some(&source(words))), []);
    assert_eq!(
        findings(b"scripts/run", Some(&source(words))),
        [starting("scripts/run", words)]
    );
}

/// A line that holds two forms is one finding, in the file's order. So is a line that holds the
/// word once in each case, and a second line that holds it in upper case alone: a search for the
/// two cases that moves past a line for one case only, or that reads one case after the other,
/// yields a line twice, out of order or not at all.
#[test]
fn a_line_that_holds_two_forms_or_the_word_in_both_cases_is_one_finding() {
    let once = "    Command::new(\"python3\");";
    let twice = "    \"#!/usr/bin/env python3\\nexec python3 x\"";
    let upper = "    \"#!/usr/bin/PYTHON\"";
    let mixed = "    \"#!/usr/bin/env python3 PYTHON\"";
    let later = "    b\"#! /usr/bin/env PYTHON3\\n\"";
    let held = format!("{upper}\n{once}\nfn pythonic() {{}}\n{mixed}\n{later}\n{twice}");
    for path in ["scripts/run.rs", "src/run.rs"] {
        assert_eq!(
            findings(path.as_bytes(), Some(held.as_bytes())),
            [upper, once, mixed, later, twice].map(|line| starting(path, line)),
            "{path}"
        );
    }
}

/// A Rust source is read by the forms alone, an entry of `scripts/` among them. The whole-word
/// reading of that directory's other entries takes a module's name, a joined path and a
/// comment, which start nothing in a Rust source.
#[test]
fn a_rust_source_under_scripts_is_read_by_the_forms_alone() {
    let passing = "mod python;\nlet stand_in = bin.join(\"python3\");\n// python3 starts nothing\n";
    assert_eq!(findings(b"scripts/run.rs", Some(passing.as_bytes())), []);
    assert_eq!(findings(b"scripts/run", Some(passing.as_bytes())).len(), 3);
    let start = "    Command::new(\"python3\");";
    let held = format!("{passing}{start}\n");
    assert_eq!(
        findings(b"scripts/run.rs", Some(held.as_bytes())),
        [starting("scripts/run.rs", start)]
    );
}

/// The rule finds the lines it tests by a byte search for the word's second letter and walks
/// no line. Over every text of up to four of these pieces, the starting lines of a file are the
/// lines of a plain walk that the file's reading takes, in the file's order and each as often
/// as it stands. A search that misses the letter at the file's first byte or the word at its
/// last bytes, or that yields a line once for each letter it holds, differs from the walk.
#[test]
fn the_starting_lines_of_a_file_are_those_a_walk_of_its_lines_takes() {
    const PIECES: [&str; 7] = ["exec py", "thon3", "\"#!/bin/PYTHON\"", "y", "Y", "\n", " "];
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..4 {
        let depth = texts.len();
        for at in from..depth {
            for piece in PIECES {
                texts.push(format!("{}{piece}", texts[at]));
            }
        }
        from = depth;
    }
    let reads: fn(&[u8]) -> bool = starts;
    let readings = [("scripts/run", reads), ("src/run.rs", launches)];
    let mut taken = 0;
    for text in &texts {
        for (path, takes) in readings {
            let walked: Vec<Finding> = text
                .split('\n')
                .filter(|line| takes(line.as_bytes()))
                .map(|line| starting(path, line))
                .collect();
            let mut found = findings(path.as_bytes(), Some(text.as_bytes()));
            found.retain(|finding| matches!(finding, Finding::Starts(..)));
            assert_eq!(found, walked, "{path}: {text:?}");
            taken += walked.len();
        }
    }
    assert!(taken > 0, "no text of the pieces holds a starting line");
}

/// Of one path and line the hosted comparison admits as many rows as the first parent lists
/// or, where that is more, as many as its tree holds: the greater count, and not their sum. A
/// comparison that took the list's count wherever the parent lists the row would fault the
/// second row of a line the parent holds twice, and one that added the counts would admit a
/// third.
#[test]
fn a_row_enters_up_to_the_greater_of_the_first_parent_s_rows_and_its_tree_s_lines() {
    let (path, line) = ("src/run.rs", "    Command::new(\"python3\");");
    let rows = |count: usize| vec![(path.to_owned(), line.to_owned()); count];
    for (listed, held) in [(1, 2), (2, 1)] {
        let parent = rows(listed);
        let starting = vec![(path.as_bytes().to_vec(), line.as_bytes().to_vec()); held];
        let faults = |count: usize| gained(&rows(count), &parent, &starting).len();
        assert_eq!(
            (faults(2), faults(3)),
            (0, 1),
            "{listed} listed, {held} held"
        );
    }
}

#[test]
fn a_tree_passes_with_exactly_the_lines_of_the_port_list() {
    let left = [
        ("a.sh", "python3 x"),
        ("a.sh", "python3 x"),
        ("b.sh", "python y"),
    ];
    let held = [
        starting("a.sh", "python3 x"),
        starting("b.sh", "python y"),
        starting("a.sh", "python3 x"),
    ];
    assert_eq!(faults(&held, &left), [] as [String; 0]);
    assert_eq!(faults(&[], &[]), [] as [String; 0]);
}

#[test]
fn a_starting_line_outside_the_port_list_is_a_fault() {
    let left = [("a.sh", "python3 x")];
    let fault =
        |path: &str, line: &str| format!("{path}: the line starts a Python interpreter: {line}");
    for (held, lines) in [
        (
            vec![starting("a.sh", "python3 x"), starting("a.sh", "python3 x")],
            vec![fault("a.sh", "python3 x")],
        ),
        (
            vec![
                starting("a.sh", "python3 x"),
                starting("a.sh", "python3 x "),
            ],
            vec![fault("a.sh", "python3 x ")],
        ),
        (
            vec![starting("a.sh", "python3 x"), starting("b.sh", "python3 x")],
            vec![fault("b.sh", "python3 x")],
        ),
        (
            vec![
                starting("a.sh", "python3 x"),
                starting("a.sh", " python3 x"),
            ],
            vec![fault("a.sh", " python3 x")],
        ),
    ] {
        assert_eq!(faults(&held, &left), lines);
    }
}

#[test]
fn a_row_of_the_port_list_that_no_line_takes_is_a_fault() {
    let left = [
        ("a.sh", "python3 x"),
        ("a.sh", "python3 x"),
        ("b.sh", "python y"),
    ];
    let gone = |path: &str, line: &str| {
        format!(
            "{path}: the port list names a line the file does not hold; remove its row from \
             the list: {line}"
        )
    };
    assert_eq!(
        faults(&[starting("a.sh", "python3 x")], &left),
        [gone("a.sh", "python3 x"), gone("b.sh", "python y")]
    );
}

#[test]
fn the_faults_name_each_path_and_stand_in_the_order_of_the_paths() {
    let found = [
        Finding::Named(b"z.py".to_vec()),
        Finding::Interpreter(b"bin/run".to_vec()),
        starting("a\n.sh", "python3 \u{1b}x"),
        Finding::Named(b"a/\xffb.py".to_vec()),
    ];
    assert_eq!(
        faults(&found, &[]),
        [
            "a\\n.sh: the line starts a Python interpreter: python3 \\u{1b}x",
            "a/\u{fffd}b.py: the file's name is a Python file's",
            "bin/run: the file's first line names a Python interpreter",
            "z.py: the file's name is a Python file's",
        ]
    );
}

/// Each row's line is one the rule takes in a file the rule reads, so a row can stand for a line
/// of the tree; a row of another kind would fail every tree.
#[test]
fn each_row_of_the_port_list_is_a_starting_line_of_a_file_the_rule_reads() {
    for (path, line) in LEFT {
        let taken = if sourced(path.as_bytes()) {
            launches(line.as_bytes())
        } else {
            scanned(path.as_bytes(), b"") && starts(line.as_bytes())
        };
        assert!(taken, "{path}: {line}");
        assert!(
            !line.contains('\n') && !line.contains("\"#"),
            "{path}: {line:?}"
        );
    }
}

#[test]
fn the_port_list_s_source_reads_as_its_rows() {
    let opens = "//! Words.\n\npub const LEFT: &[(&str, &str)] = &[";
    let rows = |rows: &[(&str, &str)]| -> Option<Vec<(String, String)>> {
        Some(
            rows.iter()
                .map(|(path, line)| ((*path).to_owned(), (*line).to_owned()))
                .collect(),
        )
    };
    assert_eq!(listed(&format!("{opens}];\n")), rows(&[]));
    assert_eq!(
        listed(&format!(
            "{opens}\n    (\"a.sh\", r#\"  x=$(python3 -c 'print(\"1\")')\"#),\n    (\n        \
             \"b/c.yml\",\n        r#\"python -m x\"#,\n    ),\n];\n"
        )),
        rows(&[
            ("a.sh", "  x=$(python3 -c 'print(\"1\")')"),
            ("b/c.yml", "python -m x")
        ])
    );
    for source in [
        String::new(),
        "pub const LEFT: &[(&str, &str)] = &[".to_owned(),
        format!("{opens}(\"a.sh\", \"python3\"),];"),
        format!("{opens}(\"a.sh\", r#\"python3\"#) (\"b.sh\", r#\"python\"#),];"),
        format!("{opens}(\"a.sh\", r#\"python3\"#)"),
        format!("{opens}(\"a.sh\", r#\"python3\"#)]"),
        format!("{opens}(\"a.sh\", r#\"python3\"#),]; fn more() {{}}"),
        format!("{opens}(\"a.sh\", r#\"python3\"#, r#\"python\"#),];"),
        format!("{opens}(\"a\\\\.sh\", r#\"python3\"#),];"),
        format!("{opens}(\"a.sh\", r#\"python3\npython\"#),];"),
        format!("{opens}(\"a.sh\", r##\"python3\"##),];"),
        format!("{opens}]; {opens}];"),
    ] {
        assert_eq!(listed(&source), None, "{source:?}");
    }
}

#[test]
fn the_port_list_reads_in_each_form_rustfmt_ends_it_behind_its_last_row() {
    let opens = "pub const LEFT: &[(&str, &str)] = &[";
    for (source, rows) in [
        (
            format!("{opens}(\"a.sh\", r#\"  python3 -c '\"#)];\n"),
            vec![("a.sh", "  python3 -c '")],
        ),
        (
            format!("{opens}(\n    \"b/c.yml\",\n    r#\"python -m x\"#,\n)];\n"),
            vec![("b/c.yml", "python -m x")],
        ),
        (
            format!("{opens}(\"a.sh\", r#\"python3\"#), (\"b.sh\", r#\"python3 -c\"#)];\n"),
            vec![("a.sh", "python3"), ("b.sh", "python3 -c")],
        ),
    ] {
        let rows: Vec<(String, String)> = rows
            .into_iter()
            .map(|(path, line)| (path.to_owned(), line.to_owned()))
            .collect();
        assert_eq!(listed(&source), Some(rows), "{source:?}");
    }
}

/// The list the tool is built with and the list an entry reads from the checkout's tree are
/// the same rows, in the same order.
#[test]
fn the_checkout_s_port_list_reads_as_the_list_the_crate_is_built_with() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(LEFT_PATH);
    let source = std::fs::read_to_string(path).expect("the port list reads");
    let read = listed(&source).expect("the port list has the form the rule reads");
    let read: Vec<(&str, &str)> = read
        .iter()
        .map(|(path, line)| (path.as_str(), line.as_str()))
        .collect();
    assert_eq!(read, LEFT);
}
