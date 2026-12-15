//! The rule's functions on lines, paths and findings they are given.

use kestrike_tools::tools::no_python::{
    Finding, LEFT, LEFT_PATH, faults, findings, listed, scanned, starts,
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
        assert!(scanned(path.as_bytes(), b""), "{path}");
        assert!(starts(line.as_bytes()), "{path}: {line}");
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
