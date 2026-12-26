//! The rule's functions on lines, paths and findings they are given.

use kestrike_tools::tools::no_python::{
    self, Finding, Held, LEFT, LEFT_PATH, Spent, faults_within, launches, matched, quoted, scanned,
    spread, starts, valued,
};

/// The findings of the entry at `path`. The rule holds the pieces of each source of these
/// cases, so a cause in the list's place fails the case that meets it.
fn findings(path: &[u8], held: Option<&[u8]>) -> Vec<Finding> {
    no_python::findings(path, held).expect("the rule holds the pieces of the source")
}

/// The fault lines of the tree whose entries gave `found`. The memory for the count of the
/// rows of `left` is given in each of these cases, so a cause in the lines' place fails the
/// case that meets it.
fn faults(found: &[Finding], left: &[(&str, &str)]) -> Vec<String> {
    no_python::faults(found, left).expect("the memory for the count of the rows is given")
}

/// The rows of the port list's text `source`, read into a room that holds every list.
fn listed(source: &str) -> Option<Vec<(String, String)>> {
    let read = no_python::listed(source, &mut { usize::MAX })?;
    Some(read.expect("the room holds the rows"))
}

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

fn launching(path: &str, line: &str) -> Finding {
    Finding::Launches(path.as_bytes().to_vec(), line.as_bytes().to_vec())
}

/// The lines of `source` that the rule takes in a Rust source, as texts.
fn launched(source: &str) -> Vec<String> {
    findings(b"crates/a/src/b.rs", Some(source.as_bytes()))
        .into_iter()
        .map(|finding| match finding {
            Finding::Launches(_, line) => String::from_utf8(line).expect("a line is UTF-8"),
            other => panic!("a Rust source gives a line that starts a program, not {other:?}"),
        })
        .collect()
}

/// Each source is one of the places of the tools crate that started a Python interpreter before
/// the class stood, as the place was written then, with the lines the class takes in it. The
/// rule without the class passed each of them.
#[test]
fn each_form_that_named_the_interpreter_as_a_program_to_start_is_refused() {
    let places: [(&str, &str, &[&str]); 9] = [
        (
            "crates/kestrike-tools/tests/judge_tlc/replay.rs",
            r#"    let mut command = match program {
        Program::Script => {
            let mut command = Command::new("python3");
            command
                .arg("-B")
                .arg(top.join(SCRIPT))
                .env("PYTHONDONTWRITEBYTECODE", "1");
            command
        }
"#,
            &[r#"            let mut command = Command::new("python3");"#],
        ),
        (
            "crates/kestrike-tools/tests/judge_tlc/replay.rs",
            r#"fn python_release() -> String {
    let mut command = Command::new("python3");
    command.arg("--version");
    let output = bounded(command, WITHIN);
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}
"#,
            &[r#"    let mut command = Command::new("python3");"#],
        ),
        (
            "crates/kestrike-tools/tests/peak_rss/recorder.rs",
            r#"    let version = Command::new("python3")
        .arg("--version")
        .output()
        .expect("python3 starts");
"#,
            &[r#"    let version = Command::new("python3")"#],
        ),
        (
            "crates/kestrike-tools/tests/peak_rss/replay.rs",
            r#"        Arm::Script(path) => {
            let mut command = Command::new("python3");
            command.arg("-B").arg(path);
            (command, path.parent())
        }
"#,
            &[r#"            let mut command = Command::new("python3");"#],
        ),
        (
            "crates/kestrike-tools/tests/scan_barriers/recorder.rs",
            r#"    let laid = laid(&row, top_files);
    let mut command = Command::new("python3");
    command
        .arg("-B")
        .arg(laid.top.join(SCRIPT))
"#,
            &[r#"    let mut command = Command::new("python3");"#],
        ),
        (
            "crates/kestrike-tools/tests/scan_barriers/recorder.rs",
            r#"    let mut version = Command::new("python3");
    version
        .arg("--version")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null());
"#,
            &[r#"    let mut version = Command::new("python3");"#],
        ),
        (
            "crates/kestrike-tools/tests/scan_tag_compare/recorder.rs",
            r#"const PYTHON: &str = "/usr/bin/python3";

        let run = ran(PYTHON, &leading, &row, &top.0);
"#,
            &[r#"const PYTHON: &str = "/usr/bin/python3";"#],
        ),
        (
            "crates/kestrike-tools/tests/scan_tag_compare/recorder.rs",
            r#"const PYTHON: &str = "/usr/bin/python3";

    let version = Command::new(PYTHON)
        .arg("-V")
        .output()
        .expect("the interpreter starts");
"#,
            &[
                r#"const PYTHON: &str = "/usr/bin/python3";"#,
                r#"    let version = Command::new(PYTHON)"#,
            ],
        ),
        (
            "crates/kestrike-tools/src/measurement_frame/declarations_tests.rs",
            r##"    script(
        &bin.join("python3"),
        &format!(
            "#!/bin/sh\n: > {} && cd {} && exec /usr/bin/python3 \"$@\"\n",
            shell_word(&ran),
            shell_word(&here)
        ),
    );
"##,
            &[r##"            "#!/bin/sh\n: > {} && cd {} && exec /usr/bin/python3 \"$@\"\n","##],
        ),
    ];
    for (path, source, lines) in places {
        let expected: Vec<Finding> = lines.iter().map(|line| launching(path, line)).collect();
        assert_eq!(
            findings(path.as_bytes(), Some(source.as_bytes())),
            expected,
            "{path}: {source}"
        );
    }
}

/// The class reads one source by its text. Two places of the tools crate named the interpreter
/// in a form it does not see, and each stands here as it was written: the name held in a field
/// and started by another function behind a lookup on the `PATH`, and the name given to a
/// function that looks it up on the host's `PATH` for a script's `exec` of the path it found.
#[test]
fn a_name_looked_up_at_run_time_passes_the_class() {
    let field = r#"            cargo: OsString::from("cargo"),
            python: OsString::from("python3"),

    let program = located(sources).map_err(|reason| fault(text!("did not run: ", reason)))?;
    let started = output_within(
        program.as_os_str(),
        &ARGS,
        sources.build(),
        sources.environ(),
        Some(content.as_bytes()),
        limit,
    )?;
"#;
    let looked_up = r##"fn python() -> PathBuf {
    host_program("python3")
}

    let python = word(&python());
    let logged = format!("#!/bin/sh\necho host >> {log}\nexec {python} \"$@\"\n");
    script(&host.join("python3"), &logged);
"##;
    for source in [field, looked_up] {
        assert_eq!(launched(source), [] as [&str; 0], "{source}");
    }
}

#[test]
fn a_stand_in_on_a_scratch_path_and_a_word_that_starts_nothing_pass_the_class() {
    for source in [
        // A case plants a script under the name and starts it by the path it built.
        r##"    let python = scratch.0.join("python3");
    script(&python, "#!/bin/sh\necho started >> log\nexit 1\n");
    let status = Command::new(&python).arg("-I").status();
"##,
        r#"    plant(&bin.join("python3"), "python3", &starts);"#,
        r#"            program: Path::new("python3"),"#,
        r#"    let started = Command::new(bin.join("python3")).status();"#,
        // A script's text starts the bare name, which the case's `PATH` resolves.
        r##"const STUB: &str = "#!/bin/sh\nexec python3 \"chaos/tools/$name\" \"$@\"\n";"##,
        r##"    script(&path, "#!/bin/sh\nexec /usr/bin/env python3 \"$@\"\n");"##,
        r##"    script(&path, "#!/bin/sh\necho /usr/bin/python3\n");"##,
        // No `#!` line opens the text.
        r#"    let text = "exec /usr/bin/python3 \"$@\"\n";"#,
        // A word of a recorded command line and a value of an environment.
        r#"            ["/usr/bin/python3".to_owned(), "tla/check.py".to_owned()],"#,
        r#"        ("PYTHONEXECUTABLE", "/elsewhere/python3"),"#,
        r#"    assert_eq!(command[..5], ["python3", "-I", "-B", "-c", "<program>"]);"#,
        // Another program, a longer name and a name with arguments.
        r#"    let mut command = Command::new("bash");"#,
        r#"    let child = Command::new("python3-config").spawn();"#,
        r#"    let child = Command::new("cpython3").spawn();"#,
        r#"    let child = Command::new("pythonic").spawn();"#,
        r#"    let child = Command::new("python3 -c").spawn();"#,
        r#"    let child = Command::new("PYTHON3").spawn();"#,
        r#"    let child = Command::new("sh").arg("-c").arg("python3").spawn();"#,
        // A constant that holds the bare name and is no program of a start.
        r#"const NAME: &str = "python3";
    let planted = bin.join(NAME);
"#,
        // A constant of another kind of value.
        r#"const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
    let child = Command::new(BINARY).spawn();
"#,
        r#"const PYTHON: &str = "3.9.25";
    let child = Command::new(PYTHON).spawn();
"#,
    ] {
        assert_eq!(launched(source), [] as [&str; 0], "{source}");
    }
    // The same bytes in a file that is no Rust source, and a Rust source the tree holds as a link.
    let start = b"    let child = Command::new(\"python3\").spawn();\n";
    assert_eq!(findings(b"notes/start.txt", Some(start)), []);
    assert_eq!(findings(b"src/start.rs", None), []);
}

#[test]
fn a_start_names_the_interpreter_by_a_literal_or_by_a_constant_of_its_source() {
    for argument in [
        r#""python""#,
        r#""python3""#,
        r#""python2.7""#,
        r#""python3.12""#,
        r#""python3.13t""#,
        r#""/usr/bin/python3""#,
        r#""venv/bin/python""#,
        r#"&"python3""#,
        r#"r"python3""#,
        r##"r#"/opt/python/bin/python3.12"#"##,
    ] {
        for start in ["Command::new", "std::process::Command::new"] {
            let line = format!("    let child = {start}({argument}).spawn();");
            assert_eq!(launched(&format!("fn run() {{\n{line}\n}}\n")), [line]);
        }
    }
    // The start is the finding where the constant holds the bare name, and the constant is one
    // as well where it holds an absolute path.
    let named = "static PYTHON: &str = \"python3\";\n\nfn run() {\n    Command::new(PYTHON);\n}\n";
    assert_eq!(launched(named), ["    Command::new(PYTHON);"]);
    let ahead = "fn run() {\n    Command::new(&HOST);\n}\n\nconst HOST: &'static str = \
                 \"/usr/bin/python3.12\";\n";
    assert_eq!(
        launched(ahead),
        [
            "    Command::new(&HOST);",
            "const HOST: &'static str = \"/usr/bin/python3.12\";"
        ]
    );
    let alone = "pub(crate) static mut HOST: &[u8] = b\"/opt/python/bin/python3\";\n";
    assert_eq!(launched(alone), [alone.trim_end()]);
    // One line with two forms is one finding.
    let twice = "const P: &str = \"/usr/bin/python3\"; fn run() { Command::new(P); }";
    assert_eq!(launched(twice), [twice]);
    // A comma behind the one argument, as rustfmt writes a call it breaks, ends no form. A reader
    // that asks for the closing parenthesis directly behind the argument passes all three.
    let broken = "fn run() {\n    let child = Command::new(\n        \"/usr/local/bin/python3\",\n    )\n    \
                  .spawn();\n}\n";
    assert_eq!(launched(broken), ["        \"/usr/local/bin/python3\","]);
    assert_eq!(
        launched("fn run() {\n    Command::new(\"python3\",);\n}\n"),
        ["    Command::new(\"python3\",);"]
    );
    let listed = "const NAME: &str = \"python3\";\n\nfn run() {\n    Command::new(&NAME, );\n}\n";
    assert_eq!(launched(listed), ["    Command::new(&NAME, );"]);
    // A second argument is no comma behind the one argument: the call is another function's.
    let two = "fn run() {\n    Command::new(\"python3\", \"-c\");\n}\n";
    assert_eq!(launched(two), [] as [&str; 0]);
    // A path may lead to the constant, as `Self::NAME` does: its last word names it. A reader
    // that takes one word for the argument passes both starts.
    let associated = "impl Runner {\n    const PYTHON: &'static str = \"python3\";\n\n    fn run() {\n        \
                      Command::new(Self::PYTHON);\n    }\n}\n";
    assert_eq!(
        launched(associated),
        ["        Command::new(Self::PYTHON);"]
    );
    let module = "mod names {\n    pub const BARE: &str = \"python3\";\n}\n\nfn run() {\n    \
                  Command::new(&self::names::BARE);\n}\n";
    assert_eq!(launched(module), ["    Command::new(&self::names::BARE);"]);
    // A path to another name is no start, whatever constant the source holds beside it.
    let other = "const HOST: &str = \"python3\";\n\nfn run() {\n    Command::new(names::GIT);\n    \
                 let planted = bin.join(HOST);\n}\n";
    assert_eq!(launched(other), [] as [&str; 0]);
}

/// A constant's type may be spelled by a macro's call in braces, and its value stands behind
/// that group. The first source starts the interpreter by such a constant, and the second
/// holds one whose value is the interpreter's absolute path, behind a group that holds a `=`
/// and a `;` of its own: each line is written by hand, and with `git` as the first value the
/// start draws none, in a source that the reader cuts for the name another constant spells.
/// A reader that ends the search for a constant's value at the first brace
/// passes both. The last two sources start nothing that they show: the brace behind a
/// function's never type, and the one behind a generic parameter of a constant's kind, open a
/// body and no type, so the static behind the body gives the parameter `N` no value. A reader
/// that passes each group in braces, or each one behind a `!`, takes `N` for a constant that
/// names the interpreter and refuses them.
#[test]
fn a_constant_s_value_is_read_behind_a_type_that_a_macro_s_call_in_braces_spells() {
    let start = "    Command::new(P);";
    let typed = |value: &str| {
        format!(
            "const NOTE: &str = \"python3 -V\";\nconst P: ty! {{ &str }} = \"{value}\";\n\nfn \
             run() {{\n{start}\n}}\n"
        )
    };
    assert_eq!(launched(&typed("python3")), [start]);
    assert_eq!(launched(&typed("git")), [] as [&str; 0]);
    let held = "static HOST: path! { = \"git\"; } = \"/usr/bin/python3\";";
    assert_eq!(launched(&format!("{held}\n")), [held]);
    let named = "static NAME: &str = \"python3\";\n\nfn run() {\n    Command::new(N);\n}\n";
    for body in [
        "fn stop<const N: usize>() -> ! {\n    loop {}\n}\n",
        "fn count<const N: usize>() {\n    let _ = N;\n}\n",
    ] {
        assert_eq!(
            launched(&format!("{body}{named}")),
            [] as [&str; 0],
            "{body}"
        );
    }
}

/// A macro's call may open its group with a round or a square bracket as well, and a
/// constant's value stands behind the whole group. Each of the three calls here spells the
/// type of a constant around a `=` and a `;` of its own, the third around a round group
/// inside its own: a start by the constant draws its line, written by hand, where the value
/// behind the group names the interpreter, and none where it is `git`, in a source that the
/// reader cuts for the name another constant spells. A reader that reads on inside the
/// round group of a macro's call takes the `git` inside the first for the constant's value
/// and passes its start, and one that ends that group at the first `)` passes the third.
/// The search passes every group in square brackets, a macro's call or not, which the
/// second call pins.
///
/// A value inside a call's round group that names the interpreter stands as the constant's
/// own: the reader expands no macro, and the search behind the group may end short of the
/// value. In the next three sources the call holds such a value: beside `git` behind the
/// group; ahead of a binding of an associated type, at which the search behind the group
/// ends; and ahead of the brace of a const argument, which ends it as well. Each start
/// draws its line, where a reader that passes every such group reads `git` for the first
/// constant and no value for the other two, and passes all three. The call of the last
/// source never closes: the search reads on inside it, and the start draws its line, where
/// a reader that finds no value behind such a call passes it.
///
/// Where the value inside the group names the interpreter, the value behind the group is
/// read as well: a compiler takes that one. The constant of the next four sources holds
/// the interpreter's absolute path behind a call whose group holds `python3`, `git`,
/// `python3` with a word between its `;` and the group's `)`, and `python3` in a round
/// group of its own ahead of `git`, and each draws the constant's
/// own line. A reader that takes the value inside the group alone holds the bare name for
/// the first constant and draws no line for it, and one that asks for the `)` directly
/// behind that `;` draws none for the third. The source behind them holds the first declaration
/// whole inside another call's round group, and draws the constant's line as well: a
/// reader that takes the value behind the outer group for the constant's draws none.
///
/// A declaration that stands inside a call's round group takes no value behind that call:
/// in the next source the call spells the type of a `let`, and the constant inside it
/// holds the bare name, so the path behind the group is the `let`'s and no line is drawn.
/// A reader that gives the value behind a group to each constant whose value stands inside
/// it draws the constant's line there. The last constant holds the path inside its call,
/// behind a round group of the call's own, and `git` behind the call: it draws no line.
#[test]
fn a_constant_s_value_is_read_behind_a_type_that_a_macro_s_call_in_round_or_square_brackets_spells()
{
    let start = "    Command::new(P);";
    let typed = |kind: &str, value: &str| {
        format!(
            "const NOTE: &str = \"python3 -V\";\nconst P: {kind} = \"{value}\";\n\nfn run() \
             {{\n{start}\n}}\n"
        )
    };
    for call in [
        "ty!(= \"git\";)",
        "ty![= \"git\";]",
        "ty!((= \"git\";) = \"git\";)",
    ] {
        assert_eq!(launched(&typed(call, "python3")), [start], "{call}");
        assert_eq!(launched(&typed(call, "git")), [] as [&str; 0], "{call}");
    }
    for (kind, value) in [
        ("ty!(= \"python3\";)", "git"),
        (
            "<Result<ty!(= \"python3\";), Box<dyn Iterator<Item = u8>>> as IntoIterator>::Item",
            "python3",
        ),
        ("Name<ty!(= \"python3\";), { N }>", "python3"),
    ] {
        assert_eq!(launched(&typed(kind, value)), [start], "{kind}");
    }
    let open = format!("const P: ty!( = \"python3\";\n\nfn run() {{\n{start}\n}}\n");
    assert_eq!(launched(&open), [start]);
    for call in [
        "ty!(= \"python3\";)",
        "ty!(= \"git\";)",
        "ty!(= \"python3\"; ignored)",
        "ty!((= \"python3\";) = \"git\";)",
    ] {
        let held = format!("const P: {call} = \"/usr/bin/python3\";");
        assert_eq!(launched(&format!("{held}\n")), [held.as_str()], "{call}");
    }
    let held = "m!(const P: ty!(= \"python3\";) = \"/usr/bin/python3\";);";
    assert_eq!(launched(&format!("{held}\n")), [held]);
    let inside = "let _: ty!(const P: &str = \"python3\";) = \"/usr/bin/python3\";";
    assert_eq!(
        launched(&format!("fn f() {{\n    {inside}\n}}\n")),
        [] as [&str; 0]
    );
    let behind = "const P: ty!((= \"python3\";) = \"/usr/bin/python3\";) = \"git\";\n";
    assert_eq!(launched(behind), [] as [&str; 0]);
}

/// A constant's type may hold the binding of an associated type in its angle brackets, and
/// the constant's value stands behind the `=` behind that type. The type here is a
/// qualified path whose first group holds such a binding, for a constant and for a static.
/// With `git` as the value the start by the name draws no line, in a source that the reader
/// cuts for the name another constant spells. With the interpreter's name the start draws
/// its line, and with the interpreter's absolute path the declaration draws its own as
/// well; each line is written by hand. A reader that takes the `=` of the binding for the
/// declaration's own finds no value for the constant and draws none of those lines, and
/// one that refuses each start by a constant of such a type refuses the source of `git`.
/// The case names every declaration whose source reads otherwise.
#[test]
fn a_constant_s_value_is_read_behind_a_type_whose_angle_brackets_hold_a_binding() {
    let start = "    Command::new(P);";
    let declared = |kind: &str, value: &str| {
        format!("{kind} P: <dyn Iterator<Item = &'static str> as Iterator>::Item = \"{value}\";")
    };
    let source = |declaration: &str| {
        format!("const NOTE: &str = \"python3 -V\";\n{declaration}\n\nfn run() {{\n{start}\n}}\n")
    };
    let mut lost = Vec::new();
    for kind in ["const", "static"] {
        let held = declared(kind, "/usr/bin/python3");
        let cases = [
            (declared(kind, "git"), Vec::new()),
            (declared(kind, "python3"), vec![start]),
            (held.clone(), vec![held.as_str(), start]),
        ];
        for (declaration, lines) in &cases {
            if launched(&source(declaration)) != *lines {
                lost.push(declaration.clone());
            }
        }
    }
    assert_eq!(lost, [] as [String; 0]);
}

#[test]
fn a_script_s_text_names_the_interpreter_behind_an_exec_by_its_absolute_path() {
    for literal in [
        r##""#!/bin/sh\nexec /usr/bin/python3 \"$@\"\n""##,
        r##""#!/bin/sh\nexec '/usr/bin/python3.12' -I\n""##,
        r##""#!/usr/bin/env bash\nset -e\ncd /tmp && exec \"/opt/py/bin/python\"\n""##,
        "r#\"#!/bin/sh\nexec /usr/bin/python3\n\"#",
        "\"#!/bin/sh\\n\\\n         exec /usr/bin/python3\\n\"",
    ] {
        let line = format!("    script(&path, {literal});");
        let first = line.lines().next().expect("a first line").to_owned();
        assert_eq!(launched(&format!("fn plant() {{\n{line}\n}}\n")), [first]);
    }
    // The label of a case arm may be the word `exec`, and the arm's own `exec` stands behind
    // it: a reader that takes the word behind the first `exec` for its path and reads on behind
    // it passes the arm. A path in quote marks may hold white space: a reader that cuts the
    // word at the white space takes `/opt/test` for the path and passes it. Each line is
    // written by hand.
    let arm = "fn plant() {\n    script(&path, \"#!/bin/sh\\ncase \\\"$1\\\" in\\nexec) exec /usr/bin/python3 \
               \\\"$@\\\" ;;\\nesac\\n\");\n}\n";
    assert_eq!(
        launched(arm),
        [
            "    script(&path, \"#!/bin/sh\\ncase \\\"$1\\\" in\\nexec) exec /usr/bin/python3 \\\"$@\\\" \
             ;;\\nesac\\n\");"
        ]
    );
    let spaced = "fn plant() {\n    script(&path, \"#!/bin/sh\\nexec '/opt/test venv/bin/python3'\\n\");\n}\n";
    assert_eq!(
        launched(spaced),
        ["    script(&path, \"#!/bin/sh\\nexec '/opt/test venv/bin/python3'\\n\");"]
    );
    // Two controls: an arm of that label that starts another program, and a quoted program
    // with the interpreter's path as its argument. A reader that takes any word behind an
    // `exec` of the line for its path refuses both.
    for text in [
        "#!/bin/sh\\ncase $1 in\\nexec) echo /usr/bin/python3 ;;\\nesac\\n",
        "#!/bin/sh\\nexec '/opt/test venv/bin/tool' /usr/bin/python3\\n",
    ] {
        let source = format!("fn plant() {{\n    script(&path, \"{text}\");\n}}\n");
        assert_eq!(launched(&source), [] as [&str; 0], "{source}");
    }
    // In double quotes a backslash takes the byte behind it, so an escaped mark closes no
    // word: the path here runs past it and past the white space to the mark that closes it.
    // The script stands in a raw literal, and the line is written by hand. A reader that ends
    // the word at the first mark takes `/opt/a\` for the path and passes it.
    let escaped = "fn plant() {\n    script(&path, r#\"#!/bin/sh\nexec \"/opt/a\\\" \
                   b/bin/python3\"\n\"#);\n}\n";
    assert_eq!(launched(escaped), ["    script(&path, r#\"#!/bin/sh"]);
    // Two controls: a program of another name whose word holds an escaped mark, with the
    // interpreter's path as its quoted argument, and a word in single quotes, where a
    // backslash takes nothing. A reader that runs a word to the last mark of its line refuses
    // the first, and one that lets a backslash take a single quote refuses the second.
    for line in [
        "exec \"/opt/a\\\" b/bin/tool\" \"/usr/bin/python3\"",
        "exec '/opt/a\\' /usr/bin/python3",
    ] {
        let source = format!("fn plant() {{\n    script(&path, r#\"#!/bin/sh\n{line}\n\"#);\n}}\n");
        assert_eq!(launched(&source), [] as [&str; 0], "{source}");
    }
    // A word may go on behind the mark that closes its quoted part: the pair of marks here
    // adds nothing, so the word is the interpreter's path. The line is written by hand. A
    // reader that takes a quoted path only where the word ends behind the closing mark passes
    // it.
    let joined = "fn plant() {\n    script(&path, \"#!/bin/sh\\nexec '/opt/test venv/bin/python3'''\\n\");\n}\n";
    assert_eq!(
        launched(joined),
        ["    script(&path, \"#!/bin/sh\\nexec '/opt/test venv/bin/python3'''\\n\");"]
    );
}

/// A reader that took a comment or a literal for code, or lost its place behind a char literal,
/// a lifetime, an escaped quote, a raw literal or a nested comment, fails one of these.
#[test]
fn the_class_reads_code_and_no_comment_and_no_text_that_holds_code() {
    for source in [
        "// let child = Command::new(\"python3\");\n",
        "/// Starts as `Command::new(\"python3\")` did.\nfn run() {}\n",
        "/* a /* nested */ Command::new(\"python3\") */\nfn run() {}\n",
        "const TEXT: &str = \"let child = Command::new(\\\"python3\\\");\";\n",
        "const TEXT: &str = r#\"let child = Command::new(\"python3\");\"#;\n",
        "const TEXT: &[u8] = b\"Command::new(\\\"python3\\\")\";\n",
        "/* never closed Command::new(\"python3\")\n",
        "const TEXT: &str = \"never closed Command::new(\\\"python3\\\")\n",
    ] {
        assert_eq!(launched(source), [] as [&str; 0], "{source}");
    }
    let start = "    Command::new(\"python3\");";
    for ahead in [
        "let quote = '\"';",
        "let quote = b'\"';",
        "let escaped = '\\'';",
        "let slash = '\\\\';",
        "let wide = '\u{e9}';",
        "fn held<'a>(text: &'a str) -> &'a str { text }",
        "let text = \"an \\\" escaped quote\";",
        "let text = \"a slash \\\\\";",
        "let text = r#\"a \"quoted\" word\"#;",
        "let text = r##\"a \"# mark\"##;",
        "let text = br\"a raw \\\";",
        "let r#type = 1;",
        "/* a /* nested */ comment */",
        "let ratio = 1 / 2; // a comment",
    ] {
        let source = format!("fn run() {{\n    {ahead}\n{start}\n}}\n");
        assert_eq!(launched(&source), [start], "{source}");
    }
}

/// Each source holds a place where a reader of Rust text can lose its place or a form its
/// reach: a lifetime's name ahead of a literal, which a reader that takes it for a raw literal's
/// prefix closes at the escaped quote and so takes the start below for a comment; a constant
/// whose array type holds a `;`; the `const` of a raw pointer's type, which declares nothing; a
/// script's text behind a backslash at a line's end; a continuation in a source with CRLF line
/// ends; and a byte order mark ahead of a constant. The second table holds starts that are the
/// first and the third form in another spelling: a generic list behind `new` and in a
/// constant's path, the type in angle brackets, a raw identifier, Rust's white space outside
/// ASCII between the pieces, a shell operator behind the path of an `exec`, and a path that a
/// continuation breaks ahead of the name. The expected lines are written by hand,
/// and the case names every source that reads otherwise.
#[test]
fn the_reader_keeps_its_place_at_a_lifetime_a_bracketed_type_a_continuation_and_a_mark() {
    let start = "    Command::new(\"python3\");";
    let cases: [(&str, &[&str]); 6] = [
        (
            "fn run() {\n    let _ = stringify!('r\"q\\\" /*\");\n    Command::new(\"python3\");\n}\n",
            &[start],
        ),
        (
            "static HOST: &[u8; 16] = b\"/usr/bin/python3\";\n",
            &["static HOST: &[u8; 16] = b\"/usr/bin/python3\";"],
        ),
        (
            "fn run() {\n    let held: *const str = \"/usr/bin/python3\";\n}\n",
            &[],
        ),
        (
            "fn plant() {\n    script(&path, \"\\\n#!/bin/sh\nexec /usr/bin/python3\n\");\n}\n",
            &["    script(&path, \"\\"],
        ),
        (
            "fn plant() {\r\n    script(&path, \"#!/bin/sh\\n\\\r\n        exec \\\r\n        \
             /usr/bin/python3\\n\");\r\n}\r\n",
            &["    script(&path, \"#!/bin/sh\\n\\\r"],
        ),
        (
            "\u{feff}const HOST: &str = \"/usr/bin/python3\";\n",
            &["\u{feff}const HOST: &str = \"/usr/bin/python3\";"],
        ),
    ];
    let spelled: [(&str, &[&str]); 7] = [
        (
            "fn run() {\n    Command::new::<&str>(\"python3\");\n}\n",
            &["    Command::new::<&str>(\"python3\");"],
        ),
        (
            "fn run() {\n    <Command>::new(\"python3\");\n}\n",
            &["    <Command>::new(\"python3\");"],
        ),
        (
            "impl<T> Runner<T> {\n    const PROGRAM: &'static str = \"python3\";\n}\n\nfn run() {\n    \
             Command::new(Runner::<u8>::PROGRAM);\n}\n",
            &["    Command::new(Runner::<u8>::PROGRAM);"],
        ),
        (
            "const r#TOOL: &str = \"python3\";\n\nfn run() {\n    Command::new(r#TOOL);\n}\n",
            &["    Command::new(r#TOOL);"],
        ),
        (
            "fn run() {\n    Command\u{2028}::new\u{85}(\u{200e}\"python3\"\u{200f}\u{2029});\n}\n",
            &["    Command\u{2028}::new\u{85}(\u{200e}\"python3\"\u{200f}\u{2029});"],
        ),
        (
            "fn plant() {\n    script(&path, \"#!/bin/sh\\n(exec /usr/bin/python3;)\\n\");\n}\n",
            &["    script(&path, \"#!/bin/sh\\n(exec /usr/bin/python3;)\\n\");"],
        ),
        (
            "fn plant() {\n    script(&path, \"#!/bin/sh\\nexec /usr/bin/\\\n        python3 -I\\n\");\n}\n",
            &["    script(&path, \"#!/bin/sh\\nexec /usr/bin/\\"],
        ),
    ];
    let lost: Vec<&str> = cases
        .iter()
        .chain(&spelled)
        .filter(|(source, lines)| launched(source) != *lines)
        .map(|(source, _)| *source)
        .collect();
    assert_eq!(lost, [] as [&str; 0]);
}

/// A start by a constant draws its line where any constant or static of the source under that
/// name holds the interpreter's name, whatever path names it: module paths do not tell two
/// constants apart. Each source holds a constant that names the interpreter beside one of the
/// same name that names another program, and the expected lines are written by hand. `modules`
/// and `deeper` hold a start of `git` by a path to another module's constant of the same name,
/// `vcs::PROGRAM` and `vcs::names::P`, which is refused though it starts nothing: a reader that
/// places a constant by its path passes those two lines, and one that lets a name's spelling
/// place a constant passes a start of the interpreter below.
#[test]
fn module_paths_tell_no_two_constants_of_one_name_apart() {
    let modules = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nmod vcs {\n    pub \
                   const PROGRAM: &str = \"git\";\n}\n\nfn run() {\n    Command::new(vcs::PROGRAM);\n    \
                   Command::new(fixture::PROGRAM);\n}\n";
    assert_eq!(
        launched(modules),
        [
            "    Command::new(vcs::PROGRAM);",
            "    Command::new(fixture::PROGRAM);"
        ]
    );
    let impls = "impl Git {\n    const NAME: &'static str = \"git\";\n\n    fn run() {\n        \
                 Command::new(Self::NAME);\n    }\n}\n\nimpl Fixture {\n    const NAME: &'static str = \
                 \"python3\";\n\n    fn run() {\n        Command::new(Self::NAME).arg(\"-V\");\n    }\n}\n";
    // `Self` and a bare name place nothing, so the start of `Git` and the bare start in `vcs`
    // count by the constant of the other block and of the source itself.
    assert_eq!(
        launched(impls),
        [
            "        Command::new(Self::NAME);",
            "        Command::new(Self::NAME).arg(\"-V\");"
        ]
    );
    let nearer = "const PROGRAM: &str = \"python3\";\n\nmod vcs {\n    const PROGRAM: &str = \
                  \"git\";\n\n    fn run() {\n        Command::new(PROGRAM);\n    }\n}\n";
    assert_eq!(launched(nearer), ["        Command::new(PROGRAM);"]);
    // A bare name is a constant that a `use` may bring as well.
    let brought = "use fixture::PROGRAM;\n\nmod fixture {\n    pub const PROGRAM: &str = \
                   \"python3\";\n}\n\nfn run() {\n    Command::new(PROGRAM);\n}\n";
    assert_eq!(launched(brought), ["    Command::new(PROGRAM);"]);
    // A path to a scope that the source does not hold tells no scope either, and fails closed.
    let elsewhere = "const PROGRAM: &str = \"python3\";\n\nfn run() {\n    \
                     Command::new(elsewhere::PROGRAM);\n}\n";
    assert_eq!(
        launched(elsewhere),
        ["    Command::new(elsewhere::PROGRAM);"]
    );
    // Five more places where the scope of a start or of its constant is easy to lose. Each is a
    // start of the interpreter and keeps its finding: a method whose argument is an `impl` of a
    // trait, a constant of the scope above behind `super`, a name that two function bodies of
    // one scope declare, a constant of another block of the same type, and a trait's constant.
    let argument = "impl Runner {\n    const NAME: &'static str = \"python3\";\n\n    fn run(extra: impl \
                    AsRef<str>) {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(argument), ["        Command::new(Self::NAME);"]);
    let above = "const PROGRAM: &str = \"python3\";\n\nmod vcs {\n    const PROGRAM: &str = \
                 \"git\";\n\n    fn run() {\n        Command::new(super::PROGRAM);\n    }\n}\n";
    assert_eq!(launched(above), ["        Command::new(super::PROGRAM);"]);
    let bodies = "fn first() {\n    const P: &str = \"git\";\n}\n\nfn second() {\n    const P: &str = \
                  \"python3\";\n    Command::new(P);\n}\n";
    assert_eq!(launched(bodies), ["    Command::new(P);"]);
    let blocks = "impl Runner {\n    const NAME: &'static str = \"python3\";\n}\n\nimpl Runner {\n    \
                  fn run() {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(blocks), ["        Command::new(Self::NAME);"]);
    let default = "trait Tool {\n    const NAME: &'static str = \"python3\";\n}\n\nimpl Tool for Runner \
                   {\n    fn run() {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(default), ["        Command::new(Self::NAME);"]);
    // A path of several words counts by its last word as well. Two modules hold a module
    // `names`: the path through `vcs` reaches the constant of `git` and the one through
    // `fixture` the interpreter's, and both are refused, since each ends in `P`.
    let deeper = "mod fixture {\n    pub mod names {\n        pub const P: &str = \"python3\";\n    \
                  }\n}\n\nmod vcs {\n    pub mod names {\n        pub const P: &str = \"git\";\n    \
                  }\n}\n\nfn run() {\n    Command::new(vcs::names::P);\n    \
                  Command::new(fixture::names::P);\n}\n";
    assert_eq!(
        launched(deeper),
        [
            "    Command::new(vcs::names::P);",
            "    Command::new(fixture::names::P);"
        ]
    );
    // A path whose first word names no scope of the source is refused as well: another `P`
    // holds the interpreter's name.
    let partial = "mod names {\n    pub const P: &str = \"git\";\n}\n\nmod other {\n    pub const P: \
                   &str = \"python3\";\n}\n\nfn run() {\n    Command::new(elsewhere::names::P);\n}\n";
    assert_eq!(
        launched(partial),
        ["    Command::new(elsewhere::names::P);"]
    );
    // A module that brings the constant by a `use` declares none.
    let brought_in = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nmod tool {\n    \
                      pub use super::fixture::PROGRAM;\n}\n\nfn run() {\n    \
                      Command::new(tool::PROGRAM);\n}\n";
    assert_eq!(launched(brought_in), ["    Command::new(tool::PROGRAM);"]);
    // `crate` names the source itself from inside a module, past the module's own constant.
    let root = "const PROGRAM: &str = \"python3\";\n\nmod vcs {\n    const PROGRAM: &str = \
                \"git\";\n\n    fn run() {\n        Command::new(crate::PROGRAM);\n    }\n}\n";
    assert_eq!(launched(root), ["        Command::new(crate::PROGRAM);"]);
    // A block of the type may stand in another module: both blocks are the type's, and the
    // start is refused where either holds the interpreter's name.
    let apart = "mod parts {\n    impl super::Runner {\n        pub const NAME: &'static str = \
                 \"python3\";\n    }\n}\n\nimpl Tool for Runner {\n    const NAME: &'static str = \
                 \"git\";\n\n    fn run() {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(apart), ["        Command::new(Self::NAME);"]);
    // A `use` brings a name past the declaration that a placing reader takes it for: the bare
    // name is the constant of `fixture` and not the block's own, and the first word of the path
    // is `fixture` under another name and not the module `tool`.
    let shadowed = "use fixture::NAME;\n\nmod fixture {\n    pub const NAME: &str = \
                    \"python3\";\n}\n\nimpl Runner {\n    const NAME: &'static str = \"git\";\n\n    fn \
                    run() {\n        Command::new(NAME);\n    }\n}\n";
    assert_eq!(launched(shadowed), ["        Command::new(NAME);"]);
    let renamed = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nmod tool {\n    pub \
                   const PROGRAM: &str = \"git\";\n}\n\nfn run() {\n    use fixture as tool;\n    \
                   Command::new(tool::PROGRAM);\n}\n";
    assert_eq!(launched(renamed), ["    Command::new(tool::PROGRAM);"]);
    // A constant of a function's body is none of the block's own, so a path to the block may
    // name another: `Self::NAME`, and `Runner::NAME` in a free function, is the trait's
    // constant here, the interpreter, beside the constant of `other`.
    let local = "trait Tool {\n    const NAME: &'static str = \"python3\";\n}\n\nimpl Tool for Runner \
                 {}\n\nimpl Runner {\n    fn other() {\n        const NAME: &str = \"git\";\n    }\n\n    \
                 fn run() {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(local), ["        Command::new(Self::NAME);"]);
    let named = "trait Tool {\n    const NAME: &'static str = \"python3\";\n}\n\nimpl Tool for Runner \
                 {}\n\nimpl Runner {\n    fn other() {\n        const NAME: &str = \"git\";\n    }\n}\n\nfn \
                 run() {\n    Command::new(Runner::NAME);\n}\n";
    assert_eq!(launched(named), ["    Command::new(Runner::NAME);"]);
    // No member takes a finding away. A block of another type of the same name, a value that
    // is another constant's, and a module that a `self` in a `use` brings under the name of a
    // module of the source: each start is the interpreter's.
    let spelled = "trait Tool {\n    const NAME: &'static str = \"python3\";\n}\n\nmod other {\n    impl \
                   Runner {\n        const NAME: &str = \"git\";\n    }\n}\n\nimpl Tool for Runner {\n    fn \
                   run() {\n        Command::new(Self::NAME);\n    }\n}\n";
    assert_eq!(launched(spelled), ["        Command::new(Self::NAME);"]);
    let unread = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nmod vcs {\n    pub \
                  const PROGRAM: &str = super::fixture::PROGRAM;\n}\n\nfn run() {\n    \
                  Command::new(vcs::PROGRAM);\n}\n";
    assert_eq!(launched(unread), ["    Command::new(vcs::PROGRAM);"]);
    let grouped = "mod fixture {\n    pub mod tool {\n        pub const PROGRAM: &str = \
                   \"python3\";\n    }\n}\n\nmod tool {\n    pub const PROGRAM: &str = \"git\";\n}\n\nfn run() \
                   {\n    use crate::fixture::tool::{self};\n    Command::new(tool::PROGRAM);\n}\n";
    assert_eq!(launched(grouped), ["    Command::new(tool::PROGRAM);"]);
    // A bare name means a constant of a block around the start. The constant of another
    // function's body and the constant of the `impl` block itself are none, so the argument of
    // `second` and of `run` counts by the constant of `fixture`.
    let another = "mod fixture {\n    pub const NAME: &str = \"python3\";\n}\n\nfn first() {\n    const \
                   NAME: &str = \"git\";\n}\n\nfn second(NAME: &str) {\n    Command::new(NAME);\n}\n";
    assert_eq!(launched(another), ["    Command::new(NAME);"]);
    let associated = "mod fixture {\n    pub const NAME: &str = \"python3\";\n}\n\nimpl Runner {\n    \
                      const NAME: &'static str = \"git\";\n\n    fn run(NAME: &str) {\n        \
                      Command::new(NAME);\n    }\n}\n";
    assert_eq!(launched(associated), ["        Command::new(NAME);"]);
    // Nine more starts of the interpreter that a place by a name's spelling passed: a bare
    // name beside a trait's member, `Self` in a trait inside a method, `Self` behind an alias
    // of the type, a type parameter of a module's name, a module in a function's body beside
    // one with no block, `crate` in a file that is no crate's root, a group of a `use` with no
    // word of its own, a literal with an escape, and a `static` that the function assigns.
    let member = r#"mod fixture {
    pub const NAME: &str = "python3";
}

trait Runner {
    const NAME: &'static str = "git";

    fn run(NAME: &str) {
        Command::new(NAME);
    }
}
"#;
    assert_eq!(launched(member), ["        Command::new(NAME);"]);
    let inner = r#"impl Outer {
    const NAME: &'static str = "git";

    fn method() {
        trait Run {
            const NAME: &'static str;

            fn start() {
                Command::new(Self::NAME);
            }
        }
        struct Py;
        impl Run for Py {
            const NAME: &'static str = "python3";
        }
    }
}
"#;
    assert_eq!(
        launched(inner),
        ["                Command::new(Self::NAME);"]
    );
    let aliased = r#"use self::Runner as Alias;

impl Runner {
    const NAME: &'static str = "python3";
}

impl Tool for Alias {
    const NAME: &'static str = "git";

    fn run() {
        Command::new(Self::NAME);
    }
}
"#;
    assert_eq!(launched(aliased), ["        Command::new(Self::NAME);"]);
    let parameter = r#"mod T {
    pub const NAME: &str = "git";
}

trait Tool {
    const NAME: &'static str = "python3";
}

fn run<T: Tool>() {
    Command::new(T::NAME);
}
"#;
    assert_eq!(launched(parameter), ["    Command::new(T::NAME);"]);
    let buried = r#"const P: &str = "python3";

mod tool;

fn other() {
    mod tool {
        pub const P: &str = "git";
    }
}

fn run() {
    Command::new(self::tool::P);
}
"#;
    assert_eq!(launched(buried), ["    Command::new(self::tool::P);"]);
    let rooted = r#"pub mod fixture {
    pub const P: &str = "python3";
}

const P: &str = "git";

fn run() {
    Command::new(crate::P);
}
"#;
    assert_eq!(launched(rooted), ["    Command::new(crate::P);"]);
    let nested = r#"mod fixture {
    pub mod tool {
        pub const PROGRAM: &str = "python3";
    }
}

mod tool {
    pub const PROGRAM: &str = "git";
}

fn run() {
    use crate::fixture::tool::{PROGRAM as OTHER, {self}};
    Command::new(tool::PROGRAM);
}
"#;
    assert_eq!(launched(nested), ["    Command::new(tool::PROGRAM);"]);
    let escaped = r#"mod fixture {
    pub const PROGRAM: &str = "python3";
}

mod vcs {
    pub const PROGRAM: &str = "\x70ython3";
}

fn run() {
    Command::new(vcs::PROGRAM);
    Command::new(fixture::PROGRAM);
}
"#;
    assert_eq!(
        launched(escaped),
        [
            "    Command::new(vcs::PROGRAM);",
            "    Command::new(fixture::PROGRAM);"
        ]
    );
    let assigned = r#"mod fixture {
    pub const P: &str = "python3";
}

static mut P: &str = "git";

fn run() {
    unsafe {
        P = fixture::P;
        Command::new(P);
    }
}
"#;
    assert_eq!(launched(assigned), ["        Command::new(P);"]);
    // A bound that opens with `::` puts three colons behind the type parameter it declares, so
    // the parameter `T` is no word of a path, and `T::NAME` is not the module's constant. A
    // `static` may be assigned, so its declared value tells nothing of what it holds at a start.
    let bound = r#"mod T {
    pub const NAME: &str = "git";
}

struct Py;

impl ::tools::Tool for Py {
    const NAME: &'static str = "python3";
}

fn run<T: ::tools::Tool>() {
    Command::new(T::NAME);
}
"#;
    assert_eq!(launched(bound), ["    Command::new(T::NAME);"]);
    let kept = r#"mod fixture {
    pub const PROGRAM: &str = "python3";
}

mod vcs {
    pub static PROGRAM: &str = "git";
}

fn run() {
    Command::new(vcs::PROGRAM);
}
"#;
    assert_eq!(launched(kept), ["    Command::new(vcs::PROGRAM);"]);
    // Eight more starts that no path of plain module words reaches: a path with a generic
    // list, a constant and a module behind an attribute, a raw `mod` that is a type's name, a
    // `self` behind `::` in a `use`, a macro in a constant's type, a start in a macro's text,
    // and a module whose name a type parameter spells in other bytes.
    let listed = r#"#[cfg(any())]
mod Option { pub const P: &str = "git"; }
trait Tr { const P: &'static str = "python3"; }
impl Tr for std::option::Option<()> {}
fn f() { std::process::Command::new(Option::<()>::P); }
"#;
    assert_eq!(
        launched(listed),
        ["fn f() { std::process::Command::new(Option::<()>::P); }"]
    );
    let rewritten = r#"const P: &str = "python3";
mod m {
    #[a::replace]
    pub const P: &str = "git";
}
fn f() { std::process::Command::new(m::P); }
"#;
    assert_eq!(
        launched(rewritten),
        ["fn f() { std::process::Command::new(m::P); }"]
    );
    let disabled = r#"#[cfg(any())]
mod String { pub const P: &str = "git"; }
trait Tr { const P: &'static str; }
impl Tr for std::string::String { const P: &'static str = "python3"; }
fn f() { std::process::Command::new(String::P); }
"#;
    assert_eq!(
        launched(disabled),
        ["fn f() { std::process::Command::new(String::P); }"]
    );
    let raw = r#"const P: &str = "python3";
struct r#mod;
impl r#mod where Self: Sized {
    const P: &'static str = "git";
    fn f() { std::process::Command::new(self::P); }
}
"#;
    assert_eq!(
        launched(raw),
        ["    fn f() { std::process::Command::new(self::P); }"]
    );
    let inward = r#"mod fixture {
    pub mod tool {
        pub const PROGRAM: &str = "python3";
    }
}

mod tool {
    pub const PROGRAM: &str = "git";
}

fn run() {
    use crate::fixture::{tool::self};
    Command::new(tool::PROGRAM);
}
"#;
    assert_eq!(launched(inward), ["    Command::new(tool::PROGRAM);"]);
    let typed = r#"const P: &str = "python3";
mod m { pub const P: ty!(= "git";) = super::P; }
fn f() { std::process::Command::new(m::P); }
"#;
    assert_eq!(
        launched(typed),
        ["fn f() { std::process::Command::new(m::P); }"]
    );
    let written = r#"const P: &str = "git";
macro_rules! make { () => { mod k { fn f() { std::process::Command::new(super::P); } } } }
mod m {
    const P: &str = "python3";
    make!();
}
"#;
    assert_eq!(
        launched(written),
        [
            "macro_rules! make { () => { mod k { fn f() { std::process::Command::new(super::P); } } \
             } }"
        ]
    );
    // The module's name is U+00E9, and the parameter spells it as U+0065 U+0301, which the
    // compiler reads as the same name: the path's word is the parameter.
    let wide = "mod \u{e9} { pub const P: &str = \"git\"; }\ntrait Tr { const P: &'static str; \
                }\nstruct Py;\nimpl Tr for Py { const P: &'static str = \"python3\"; }\nfn \
                f<e\u{301}: Tr>() { std::process::Command::new(\u{e9}::P); }\n";
    assert_eq!(
        launched(wide),
        ["fn f<e\u{301}: Tr>() { std::process::Command::new(\u{e9}::P); }"]
    );
}

/// The remedy for a refused path to another module's constant of the same name: the harmless
/// constant and its uses take a distinct name. The source is `modules` of the case above with
/// the constant of `vcs` renamed to `GIT`, and the expected line is written by hand: the rename
/// clears the line of the `git` start and no other. A reader that refuses each start by a
/// constant in a source that holds the interpreter's name under any name keeps the cleared line.
#[test]
fn a_rename_of_the_harmless_constant_clears_its_line_and_no_other() {
    let renamed = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nmod vcs {\n    pub \
                   const GIT: &str = \"git\";\n}\n\nfn run() {\n    Command::new(vcs::GIT);\n    \
                   Command::new(fixture::PROGRAM);\n}\n";
    assert_eq!(launched(renamed), ["    Command::new(fixture::PROGRAM);"]);
}

/// A `use` with `as` brings a constant under another name, and the new name counts as the name
/// it was brought from: a start by it draws its line where a constant of the source under the
/// old name holds the interpreter's name. The expected lines are written by hand. A reader
/// that takes a start's word by its own spelling alone passes the first three sources, the
/// third of which renames a name twice; one that takes the new name for the interpreter's
/// whatever it was brought from refuses the fourth; and one that takes every `as` of a source
/// for a rename refuses the last, where the `as` stands in a macro's text and `TOOL` is `git`.
#[test]
fn a_name_that_a_use_renames_counts_as_the_name_it_was_brought_from() {
    let renamed = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n}\n\nuse fixture::PROGRAM as \
                   TOOL;\n\nfn run() {\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(renamed), ["    Command::new(TOOL);"]);
    let grouped = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n    pub const FLAG: &str = \
                   \"-V\";\n}\n\nmod tool {\n    pub use super::fixture::{FLAG, PROGRAM as NAME};\n}\n\nfn \
                   run() {\n    Command::new(tool::NAME).arg(tool::FLAG);\n}\n";
    assert_eq!(
        launched(grouped),
        ["    Command::new(tool::NAME).arg(tool::FLAG);"]
    );
    let twice = "fn run() {\n    use tool::NAME as LAST;\n    Command::new(LAST);\n}\n\nmod tool {\n    pub \
                 use super::fixture::PROGRAM as NAME;\n}\n\nmod fixture {\n    pub const PROGRAM: &str = \
                 \"python3\";\n}\n";
    assert_eq!(launched(twice), ["    Command::new(LAST);"]);
    let harmless = "mod fixture {\n    pub const PROGRAM: &str = \"python3\";\n    pub const GIT: &str = \
                    \"git\";\n}\n\nuse fixture::GIT as TOOL;\n\nfn run() {\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(harmless), [] as [&str; 0]);
    let quoted = "const PROGRAM: &str = \"python3\";\nconst TOOL: &str = \"git\";\n\nfn run() {\n    let \
                  cast = stringify!(PROGRAM as TOOL);\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(quoted), [] as [&str; 0]);
    // In a macro's text the path of a `use` may open with `$crate`. The first start is the
    // interpreter's and its line is written by hand; the second is the control, a name
    // brought from the constant of `git`. A reader that ends a `use` at the `$` passes the
    // first, and one that refuses each start behind such a `use` refuses the second.
    let rooted = "pub const PROGRAM: &str = \"python3\";\npub const GIT: &str = \"git\";\n\nmacro_rules! \
                  go {\n    () => {{\n        use $crate::PROGRAM as TOOL;\n        use $crate::GIT as \
                  VCS;\n        Command::new(TOOL);\n        Command::new(VCS)\n    }};\n}\n";
    assert_eq!(launched(rooted), ["        Command::new(TOOL);"]);
}

/// In a macro's text the path of a `use` may hold a repetition: `$(`, its pieces, `)`, a
/// separator or none, and a mark. The reader passes it and reads on, so a rename behind it or
/// inside it whose two names the source spells counts as any other: a start by the new name
/// draws its line where the constant brought under it holds the interpreter's name. The first
/// four imports hold a repetition with no separator, with `::`, with a comma, and one that
/// holds the rename itself. In the next three the name that is brought ends the repetition or
/// stands ahead of one that may stand no time, and `as` stands behind the mark, with `::`,
/// with no separator and with the mark `?`. The eighth holds a repetition inside a repetition.
/// In the ninth two repetitions that may stand no time stand one behind the other behind the
/// name, and in the tenth one stands inside a repetition, behind the name: the name may end
/// the path through both. In the eleventh a repetition that may stand no time opens another,
/// and `as` stands behind the inner mark; in the twelfth such a repetition is all that one
/// which stands once or more holds; in the thirteenth `as` opens a repetition. In each of
/// these three the first piece of a repetition stands directly behind the name, and with no
/// turn of the inner part the import brings the name. Each line is written by hand. With the
/// values of the two constants changed about, the new name is brought from the constant of
/// `git` and the start draws no line. A reader that ends a `use` at the `(` of a repetition
/// passes the thirteen starts, one that asks a word directly ahead of `as` passes the fifth
/// to the seventh and the ninth to the thirteenth, one that keeps the name through one
/// repetition alone passes the ninth and the tenth, one whose repetition opens with no word
/// that may end the path passes the last three of them, and one that takes a name behind
/// such a `use` for the interpreter's refuses the controls.
///
/// The last two imports hold three repetitions that may stand no time, one inside another
/// behind the name, and such a repetition around a tree in braces: with no turn of the
/// outermost repetition each brings the name. A reader that holds what two open repetitions
/// restore and no more passes the first of the two, and one whose brace leaves none of the
/// words that its repetition was entered with passes the second.
#[test]
fn a_rename_beside_a_repetition_in_the_path_of_a_use_counts_as_any_other() {
    for import in [
        "use $($module::)*PROGRAM as TOOL;",
        "use $($module)::+::PROGRAM as TOOL;",
        "use $crate::{$($module),*, PROGRAM as TOOL};",
        "use $($module::{PROGRAM as TOOL}),*;",
        "use $($module::PROGRAM)::+ as TOOL;",
        "use $($module::PROGRAM)+ as TOOL;",
        "use a::PROGRAM$(::$module)? as TOOL;",
        "use $($module::$($module::)*)*PROGRAM as TOOL;",
        "use crate::PROGRAM$(::$a)?$(::$b)? as TOOL;",
        "use $(a::PROGRAM$(::b)?)+ as TOOL;",
        "use crate::PROGRAM$( $(::$m)? as TOOL )?;",
        "use crate::PROGRAM$($(::$m)?)+ as TOOL;",
        "use crate::PROGRAM$( as TOOL )?;",
        "use crate::PROGRAM$($($(::$m)?)?)? as TOOL;",
        "use crate::PROGRAM$(::{a, b})? as TOOL;",
    ] {
        let source = |program: &str, other: &str| {
            format!(
                "const PROGRAM: &str = \"{program}\";\nconst OTHER: &str = \"{other}\";\n\nmacro_rules! \
                 start {{\n    ($($module:ident),*) => {{\n        {import}\n        \
                 Command::new(TOOL);\n    }};\n}}\n"
            )
        };
        assert_eq!(
            launched(&source("python3", "git")),
            ["        Command::new(TOOL);"],
            "{import}"
        );
        assert_eq!(
            launched(&source("git", "python3")),
            [] as [&str; 0],
            "{import}"
        );
    }
}

/// What a `use` with a `$(` brings is read from the names the source spells and from a group
/// that is a repetition. In each of the first six sources the constant `PROGRAM` names the
/// interpreter and the start by `TOOL` starts nothing that the source shows: a macro's
/// parameter `$PROGRAM` stands ahead of `as`, inside a repetition and behind one, a parameter
/// ends the path behind the constant's name, inside a repetition and ahead of one, a group has
/// no mark, and a group's `)` stands ahead of the brace that closes the tree around the `use`,
/// with a `*` behind that brace. None draws a line. A reader that takes the word ahead of `as`
/// whatever stands ahead of it refuses the first two, one that takes the last word it passed
/// for the path's last refuses the next two, one that records a rename before it knows the
/// group for a repetition refuses the fifth, and one that takes any piece for a separator
/// refuses the sixth. Three sources more stay refused, as the reader without
/// repetitions refuses them: a parameter ahead of `as` in a `use` with no repetition, and a
/// `use` of its own inside a group, one that is no repetition and one that is. An inner `use`
/// is read on its own, its parameter among its names: a reader that takes it for words of the
/// outer path passes the last of the three. Two sources behind them hold an inner `use`
/// three repetitions deep and one in braces inside a repetition, and stay refused alike.
#[test]
fn a_parameter_ahead_of_as_and_a_group_that_is_no_repetition_bring_no_name() {
    let source = |text: &str| format!("const PROGRAM: &str = \"python3\";\n\n{text}\n");
    let start = "        Command::new(TOOL);";
    let ruled = |matcher: &str, import: &str| {
        format!(
            "macro_rules! start {{\n    ({matcher}) => {{\n        {import}\n{start}\n    }};\n}}"
        )
    };
    let called = |text: &str| format!("fn run() {{\n        let _ = {text};\n{start}\n}}");
    for harmless in [
        ruled(
            "$($PROGRAM:ident),+",
            "use crate::bins::{$($PROGRAM as TOOL),+};",
        ),
        ruled(
            "$PROGRAM:ident, $($m:ident),*",
            "use $($m::)*$PROGRAM as TOOL;",
        ),
        ruled("$($m:ident),+", "use $(PROGRAM::$m)::+ as TOOL;"),
        ruled(
            "$p:ident, $($m:ident),*",
            "use PROGRAM::$p$(::$m)* as TOOL;",
        ),
        called("stringify!(use $(PROGRAM as TOOL))"),
        called("stringify!({ use $(tag) } * PROGRAM as TOOL)"),
    ] {
        assert_eq!(launched(&source(&harmless)), [] as [&str; 0], "{harmless}");
    }
    // A `}` that the `use` did not open ends a `use` that holds a repetition, so the rename
    // behind the brace is no part of the import. A reader that reads on past the brace
    // refuses the source.
    let outside = called("stringify!({ use $(tag)* } * PROGRAM as TOOL)");
    assert_eq!(launched(&source(&outside)), [] as [&str; 0], "{outside}");
    // The word ahead of a repetition is the path's last only where the repetition stands
    // directly behind it and `as` stands behind that repetition's mark. In the first and the
    // third source `as` stands inside the repetition behind `PROGRAM`, behind the mark of an
    // inner one. In the second and the fourth `::` stands between `PROGRAM` and the
    // repetition, which stands once or more in the one and may stand no time in the other,
    // and in the fifth a comma stands there, so the repetition opens another entry of the
    // `use`. A reader that takes the last word ahead of the outermost repetition for the
    // word that `as` renames refuses the first and the third, one that takes it across `::`
    // the fourth, and one that takes it across a comma the fifth.
    for apart in [
        ruled(
            "$($($m:ident),+)?",
            "use crate::{PROGRAM$(, $($m)::+ as TOOL)?};",
        ),
        ruled(
            "$($name:ident),+",
            "use crate::PROGRAM::$($name)::+ as TOOL;",
        ),
        ruled("$($($m:ident),+)?", "use PROGRAM$(::$($m)::+ as TOOL)?;"),
        ruled(
            "$($name:ident),*",
            "use crate::PROGRAM::$($name)::* as TOOL;",
        ),
        ruled("$($m:ident),*", "use crate::{PROGRAM, $($m)::* as TOOL};"),
    ] {
        assert_eq!(launched(&source(&apart)), [] as [&str; 0], "{apart}");
    }
    // A repetition that stands once or more leaves the word ahead of it no place at the
    // path's end, and here its own last word is a parameter. A reader that takes the word
    // ahead of any repetition for one that may end the path refuses the source.
    let mandatory = ruled("$($a:ident),+", "use crate::PROGRAM$(::$a)+ as TOOL;");
    assert_eq!(
        launched(&source(&mandatory)),
        [] as [&str; 0],
        "{mandatory}"
    );
    // A piece of a repetition that leaves no word to end the path leaves none of the words
    // that the repetition was entered with either, for the pieces behind it. In the first
    // source the repetition stands once or more and holds `::x` ahead of an inner one that
    // may stand no time; in the second `::x` stands ahead of such an inner one and `as`
    // behind the inner mark. The import brings `x` or what a parameter names, and never
    // `PROGRAM`. A reader that takes a repetition which stands once or more for one that may
    // stand no time wherever it holds a repetition refuses the first, and one whose inner
    // repetition restores the words of the outer one's entry refuses the second.
    for cleared in [
        ruled(
            "$(@ $($m:ident)?)+",
            "use crate::PROGRAM$(::x$(::$m)?)+ as TOOL;",
        ),
        ruled(
            "$(@ $($m:ident)?)?",
            "use crate::PROGRAM$(::x $(::$m)? as TOOL)?;",
        ),
    ] {
        assert_eq!(launched(&source(&cleared)), [] as [&str; 0], "{cleared}");
    }
    for refused in [
        ruled("$m:ident, $PROGRAM:ident", "use $m::$PROGRAM as TOOL;"),
        called("stringify!(use $(use PROGRAM as TOOL))"),
        called("stringify!(use $(use $PROGRAM as TOOL)*)"),
    ] {
        assert_eq!(launched(&source(&refused)), [start], "{refused}");
    }
    // An inner `use` is read on its own at any depth of the repetitions around it and inside
    // braces. A reader that reads it so where one repetition is open and no more passes the
    // first source, and one that reads it so directly behind a repetition's `(` alone passes
    // the second.
    for inner in [
        called("stringify!(use $($($(use $PROGRAM as TOOL)*)*)*)"),
        called("stringify!(use $({ use $PROGRAM as TOOL })*)"),
    ] {
        assert_eq!(launched(&source(&inner)), [start], "{inner}");
    }
}

/// A source of two constants, the first under the name `constant`, each with one of the two
/// `values`, and a macro with the matcher `matcher` whose text holds `text` and a start by
/// `name`. The start's line is the second that `started_under` gives. The reader reads the
/// pieces that a source spells and expands no macro, so a case of such a source holds the
/// tokens of `text`, not what a call of the macro expands to, and the macro need not
/// compile.
fn started_under(
    matcher: &str,
    constant: &str,
    values: [&str; 2],
    text: &str,
    name: &str,
) -> (String, String) {
    let start = format!("        Command::new({name});");
    let source = format!(
        "const {constant}: &str = \"{}\";\nconst OTHER: &str = \"{}\";\n\nmacro_rules! start \
         {{\n    ({matcher}) => {{\n        {text}\n{start}\n    }};\n}}\n",
        values[0], values[1]
    );
    (source, start)
}

/// The source of [`started_under`] with a matcher of one repeated parameter `$use`, whatever
/// parameters `text` names.
fn started(constant: &str, values: [&str; 2], text: &str, name: &str) -> (String, String) {
    started_under("$($use:ident),*", constant, values, text, name)
}

/// The forms of a macro's repetition that the reader does not read as one, each of which
/// hides the start it stands in: the repetition in the generic list behind `new` and in a
/// generic list of the argument's path, with the separator `>`, `<` or `=>`, and the
/// repetition in the start itself, in the argument's path and around the
/// list behind `new`. The constant and the literal name the interpreter, and no row draws a
/// line. The case pins a limit and no goal: a reader that reads one of these forms draws
/// its line, as one that reads a repetition which opens the argument by its first turn
/// draws the seventh, and the sentence that names the form as passing then goes with its
/// row. The last row is the control, the first list with a comma for its separator, which
/// draws its line: a reader that reads no start behind a list that holds a parameter
/// passes it.
#[test]
fn a_repetition_that_the_reader_does_not_read_as_one_hides_the_start_it_stands_in() {
    for (start, drawn) in [
        ("Command::new::<$($t)>*>(\"python3\");", false),
        ("Command::new::<$($t)<*>(\"python3\");", false),
        ("Command::new::<$($t)=>*>(\"python3\");", false),
        ("Command::new(Runner::<$($t)>*>::P);", false),
        ("Command::new(Runner::<$($t)<*>::P);", false),
        ("Command::new(Runner::<$($t)=>*>::P);", false),
        ("Command::new($($module::P)::+);", false),
        ("Command::new$(::<$t>)?(\"python3\");", false),
        ("Command::new::<$($t),*>(\"python3\");", true),
    ] {
        let start = format!("    {start}");
        let source = format!("const P: &str = \"python3\";\nfn run() {{\n{start}\n}}\n");
        let expected: Vec<String> = drawn.then_some(start).into_iter().collect();
        assert_eq!(launched(&source), expected, "{source}");
    }
}

/// A macro's parameter ahead of `as` brings no name behind the start of the first
/// repetition of its `use`, and ahead of that start it brings its word, as in a `use` with
/// no repetition. The two imports hold the same members in either order, beside a constant
/// of the parameter's name that names the interpreter. The one whose rename stands ahead of
/// the repetition draws the line of its start, written by hand: a reader that takes no such
/// rename of a `use` that holds a repetition passes it. The other draws none.
#[test]
fn a_parameter_ahead_of_as_brings_its_word_ahead_of_the_first_repetition_of_its_use() {
    let matcher = "$PROGRAM:ident, $($extra:ident),*";
    let values = ["python3", "git"];
    let ahead = "use crate::bins::{$PROGRAM as TOOL, $($extra),*};";
    let (source, start) = started_under(matcher, "PROGRAM", values, ahead, "TOOL");
    assert_eq!(launched(&source), [start]);
    let behind = "use crate::bins::{$($extra),*, $PROGRAM as TOOL};";
    let (source, _) = started_under(matcher, "PROGRAM", values, behind, "TOOL");
    assert_eq!(launched(&source), [] as [&str; 0]);
}

/// A `*` in the path of a `use` brings every name of a module and spells none, so inside a
/// repetition it leaves no word to end the path, as it leaves none outside one. In the
/// first import the repetition holds the `*` alone and stands once or more, so the import
/// never ends with the name ahead of it, and the start by the new name draws no line: a
/// reader whose `*` leaves the words ahead of it refuses the source. In the second the
/// repetition may stand no time, and with no turn of it the import brings the name: the
/// start draws its line, written by hand, which a reader that drops the words a repetition
/// was entered with at a `*` loses.
#[test]
fn a_star_in_a_repetition_of_a_use_leaves_no_word_to_rename() {
    let values = ["python3", "git"];
    let (source, _) = started("P", values, "use crate::P$(*)+ as TOOL;", "TOOL");
    assert_eq!(launched(&source), [] as [&str; 0]);
    let (source, start) = started("P", values, "use crate::P$(*)? as TOOL;", "TOOL");
    assert_eq!(launched(&source), [start]);
}

/// A name spelled `r#as` is a name, and as the first piece of a repetition of a `use` it
/// renames nothing: the import here brings `P` under no other name, so the start by `TOOL`
/// draws no line. A reader that takes the word for the keyword whatever spells it refuses
/// the source. With the keyword in the name's place the import renames `P`, and the start
/// draws its line, written by hand. Between two words the name is a word as well: in the
/// last import a name `r#as` stands behind a parameter `$use`, and the second reading of
/// the import brings the constant `r#use` under no name by it, so the start draws no line,
/// where a reader that takes the word for the keyword there refuses it.
#[test]
fn a_name_spelled_as_renames_nothing_where_it_opens_a_repetition_of_a_use() {
    let values = ["python3", "git"];
    let (source, _) = started("P", values, "use crate::P$(r#as TOOL)?;", "TOOL");
    assert_eq!(launched(&source), [] as [&str; 0]);
    let (source, start) = started("P", values, "use crate::P$(as TOOL)?;", "TOOL");
    assert_eq!(launched(&source), [start]);
    let second = "use crate::{$(m $use r#as as TOOL),+};";
    let (source, _) = started("r#use", values, second, "TOOL");
    assert_eq!(launched(&source), [] as [&str; 0]);
}

/// The `const` of a raw pointer's type declares nothing, also where the pointer's type is a
/// qualified path: behind the word `std` of `*const std::primitive::str` stands the `::` of
/// a path and no `:` of a declaration. The control is a constant whose type opens with
/// `::`, so that three colons stand behind its name: the start by it draws its line,
/// written by hand, and a reader that asks for no second `:` behind a declaration's name
/// passes it. The `let` of the second source holds the interpreter's absolute path behind
/// such a pointer's type and draws no line: a reader that takes the first `:` of a `::`
/// for the `:` of a declaration reads `std` as a constant whose value is that path.
#[test]
fn the_const_of_a_raw_pointer_to_a_qualified_type_declares_nothing() {
    let rooted = "const P: ::module::Ty = \"python3\";\n\nfn run() {\n    Command::new(P);\n}\n";
    assert_eq!(launched(rooted), ["    Command::new(P);"]);
    let pointer =
        "fn run() {\n    let held: *const std::primitive::str = \"/usr/bin/python3\";\n}\n";
    assert_eq!(launched(pointer), [] as [&str; 0]);
}

/// A static named `r#mut` is a declaration as any other, and the start by its name draws its
/// line, written by hand: the word behind `static` is the keyword `mut` only where the
/// source spells it plain. A reader that passes the word whatever spells it finds no name
/// for the declaration and passes the start. A constant of that name is read alike.
#[test]
fn a_static_that_a_raw_name_names_mut_is_a_declaration() {
    for kind in ["static", "const"] {
        let start = "    Command::new(r#mut);";
        let source = format!("{kind} r#mut: &str = \"python3\";\n\nfn run() {{\n{start}\n}}\n");
        assert_eq!(launched(&source), [start], "{kind}");
    }
}

/// A name spelled `r#as` between two words of a `use` is a name as any other, and the
/// keyword behind it renames it: `use r#as as TOOL;` brings the constant `r#as` under the
/// name `TOOL`. The source holds that import beside a constant `r#use`. Where the constant
/// `r#as` names the interpreter the start by `TOOL` draws its line, written by hand: that
/// is the control, a real rename. With the values of the two constants changed about the
/// import renames the constant of `git`, and the start draws no line. A reader that takes
/// the raw name for the keyword records a rename from the word `use` to the word `as` as
/// well, takes `TOOL` for a name of the constant `r#use` and refuses that source.
#[test]
fn a_name_spelled_as_between_two_words_of_a_use_is_renamed_and_renames_nothing() {
    let start = "    Command::new(TOOL);";
    let source = |named: &str, other: &str| {
        format!(
            "const r#use: &str = \"{other}\";\nconst r#as: &str = \"{named}\";\nuse r#as as \
             TOOL;\n\nfn run() {{\n{start}\n}}\n"
        )
    };
    assert_eq!(launched(&source("python3", "git")), [start]);
    assert_eq!(launched(&source("git", "python3")), [] as [&str; 0]);
}

/// A repetition that may stand more than once with no separator puts its first piece
/// directly behind its last, so an `as` that opens it renames the last words of the turn
/// before. In the first import the `as` opens a repetition that may stand no time, which
/// opens one that stands once or more and ends with `P`: a second turn renames `P`. In the
/// second the `as` opens such a repetition itself. Each start draws its line, written by
/// hand, and none with the values of the two constants changed about. A reader that gives
/// an `as` the words ahead of its repetition alone passes both starts. The last two imports
/// bring `P` under no other name: the turns of the one stand apart behind a comma, and the
/// other stands once at the most. A reader that gives the first piece of every repetition
/// the words that its pieces leave refuses them. In the last three a char literal, of which
/// the reader makes no piece, stands for the separator or for the repetition's first piece,
/// so no turn puts an `as` behind `P`: a reader that takes two pieces with such a literal
/// between them for one behind the other refuses them. In the two imports behind those the
/// literal is the first piece of a repetition that `P` stands ahead of, in an import that
/// the keyword opens and in one that a parameter `$use` opens: the `as` behind the literal
/// casts it and renames nothing, where a reader that gives that `as` the words its
/// repetition was entered with, ahead of its look for the literal, refuses both. In the
/// three behind those a comment or white space outside ASCII stands beside the literal,
/// between a `)` and it and between a `(` and it: a reader that looks for the literal's
/// quote behind ASCII white space alone misses it and refuses them. And the comment in the
/// last import of the first list holds a quoted letter and no literal: the start draws its
/// line, which a reader that takes a quote of a comment for a literal passes.
#[test]
fn an_as_that_opens_a_repetition_renames_the_last_words_of_the_turn_before_it() {
    for import in [
        "use crate::{G $($(as TOOL, $x)?, P)+};",
        "use crate::{G $(as TOOL, P)*};",
        "use crate::{G $(as TOOL, P) /* 'a' */ *};",
    ] {
        let (source, start) = started("P", ["python3", "git"], import, "TOOL");
        assert_eq!(launched(&source), [start], "{import}");
        let (source, _) = started("P", ["git", "python3"], import, "TOOL");
        assert_eq!(launched(&source), [] as [&str; 0], "{import}");
    }
    for import in [
        "use crate::{G $($(as TOOL, $x)?, P),+};",
        "use crate::{G $($(as TOOL, $x)?, P)?};",
        "use crate::{G $(as TOOL, $x, P)'a'+};",
        "use crate::{G $('a' as TOOL, $x, P)+};",
        "use crate::{G $($('a' as TOOL, $x)?, P)+};",
        "use crate::{P $('a' as TOOL, $x)?};",
        "let _ = stringify!($use crate::P $('x' as TOOL)?;);",
        "use crate::{G $(as TOOL, $x, P) /* gap */ 'a'+};",
        "use crate::{G $(as TOOL, $x, P)\u{2028}'a'+};",
        "use crate::{G $(/* gap */ 'a' as TOOL, $x, P)+};",
    ] {
        let (source, _) = started("P", ["python3", "git"], import, "TOOL");
        assert_eq!(launched(&source), [] as [&str; 0], "{import}");
    }
}

/// An `as` that opens a repetition behind one that may stand no time, inside a repetition
/// that may stand more than once with no separator, can open a turn of that outer
/// repetition: in a turn where the repetition ahead of it stands no time, it stands
/// directly behind the last piece of the turn before. The reader does not take it for one
/// that opens the turn. In the first import `$(::$m)?` stands ahead of `$(as TOOL, $x)?`,
/// so two turns can spell `P as TOOL`; in the second the `as` of `B` stands behind
/// `$(as A, $x)?`, so two turns can spell `P as B`. The constant `P` names the
/// interpreter, and neither start draws a line. The case pins a limit and no goal: a
/// reader that takes such an `as` for one that opens the turn draws both lines, and the
/// sentence that names the form as passing then goes with its row. The last row is the
/// control, the start by the first name of the second import, whose `as` opens the outer
/// repetition by its own first piece: it draws its line, which a reader that renames
/// nothing through a repetition that holds two such repetitions passes.
#[test]
fn an_as_behind_a_repetition_that_may_stand_no_time_is_not_taken_to_open_the_turn() {
    let ahead = "use crate::{G $($(::$m)? $(as TOOL, $x)?, P)+};";
    let siblings = "use crate::{G $($(as A, $x)? $(as B, $y)?, P)+};";
    for (import, name, drawn) in [
        (ahead, "TOOL", false),
        (siblings, "B", false),
        (siblings, "A", true),
    ] {
        let (source, start) = started("P", ["python3", "git"], import, name);
        let expected: Vec<String> = drawn.then_some(start).into_iter().collect();
        assert_eq!(launched(&source), expected, "{import}: {name}");
    }
}

/// A word `use` opens an import only where it is the keyword. A constant may be named
/// `r#use` and a macro's parameter `$use`, and in the path of a `use` each is a piece of that
/// import as any other name and parameter. In the first source the constant `r#use` stands
/// ahead of a repetition that may stand no time, and in the second a parameter `$use` stands
/// inside such a repetition behind the constant `PROGRAM`: each start draws its line, written
/// by hand, and none with the values of the two constants changed about. A reader that ends
/// the walk of a `use` at each word `use` and reads a new import from there passes both
/// starts, and one that takes a raw name alone for a piece of the import passes the second.
#[test]
fn a_name_and_a_parameter_spelled_use_end_no_use_that_holds_them() {
    for (constant, import, name) in [
        ("r#use", "use crate::r#use$(::$m)? as T;", "T"),
        ("PROGRAM", "use a::PROGRAM$(::$use)? as TOOL;", "TOOL"),
    ] {
        let (source, start) = started(constant, ["python3", "git"], import, name);
        assert_eq!(launched(&source), [start], "{import}");
        let (source, _) = started(constant, ["git", "python3"], import, name);
        assert_eq!(launched(&source), [] as [&str; 0], "{import}");
    }
}

/// Behind a name `r#use` and behind a parameter `$use` inside an import, a parameter ahead
/// of `as` brings its word, inside a repetition as outside one. In the first import the
/// parameter `$use` itself stands ahead of `as`, beside a constant `r#use`; in the second a
/// parameter `$P` stands behind the name `r#use`, beside a constant `P`; in the third it
/// stands behind a `}` that the `use` did not open, in a `use` with a repetition. Each start
/// draws its line, written by hand, and none with the values of the two constants changed
/// about. A reader that reads no piece of an import a second time passes all three starts.
/// Each source's macro has a matcher that names the parameters of its text.
#[test]
fn a_parameter_ahead_of_as_brings_its_word_behind_a_word_use_that_is_no_keyword() {
    for (matcher, constant, import, name) in [
        (
            "$($use:ident),+",
            "r#use",
            "use crate::bins::{$($use as TOOL),+};",
            "TOOL",
        ),
        (
            "$($P:ident),+",
            "P",
            "use crate::{$(r#use::$P as T),+};",
            "T",
        ),
        (
            "$use:ident, $P:ident, $($m:ident),*",
            "P",
            "let _ = stringify!(use $($m)* $use Self},} $P as T);",
            "T",
        ),
    ] {
        let (source, start) = started_under(matcher, constant, ["python3", "git"], import, name);
        assert_eq!(launched(&source), [start], "{import}");
        let (source, _) = started_under(matcher, constant, ["git", "python3"], import, name);
        assert_eq!(launched(&source), [] as [&str; 0], "{import}");
    }
}

/// The keyword `use` opens an import, and so does a parameter `$use`, which a call can fill
/// with the keyword, unless `as` or one `:` stands directly behind it, as in a cast and in
/// the matcher that names it. A name `r#use` opens none.
/// The first five texts hold no import where the word stands: a cast by the name, a cast by
/// the parameter, a cast of a path through the name, a qualified path behind an import
/// that its `;` ended, and a cast of a parameter behind the name under a matcher that names
/// a parameter `$use`. None draws a line, though the constant names the interpreter: a
/// reader that reads a rename behind every word `use` refuses all five, and one that opens
/// a walk at the matcher, where one `:` stands behind the parameter, refuses the second and
/// the fifth. In the next four
/// the word stands inside an import whose walk ended ahead of it, at a repetition whose
/// separator is two pieces or at a group with no mark, and the rename behind it counts: each
/// start draws its line, written by hand. In the last of them the rename stands behind a
/// repetition of its own, which the walk taken up at the name reads: a reader that opens a
/// walk at the keyword alone passes that start. In the next four texts a call can make an
/// import that the keyword does not spell or that a `;` of the text does not end: the
/// parameter `$use` ahead of a path, a `;` in a group that may stand no time, a `;`
/// that separates the turns of a repetition inside the import's braces, and one that
/// separates the turns of a repetition which holds the keyword itself, whose last turn
/// leaves its import open for the name behind the repetition. Each start draws
/// its line: a reader that opens no walk at a parameter passes the first, one that ends
/// an import at every `;` passes the other three, and one that takes a `;` for a separator
/// only behind a repetition opened since the import's keyword passes the last. In the three
/// texts behind those a parameter `$use` opens the import directly behind a `(`: the `(` of
/// a repetition that may stand no time, and the `(` of a transcriber in round brackets,
/// ahead of a path and of one that opens with `::`. Each start draws its line, where a
/// reader that opens no import at a parameter behind a `(` passes all three. None of the
/// eleven draws a line with the values of the two constants changed about: a reader that
/// refuses each start behind such a word draws one. Each source's macro has a matcher that
/// names the parameters of its text, and none where the text names no parameter. The
/// sources of the last two are written here, since the helper gives a transcriber in braces.
#[test]
fn a_word_use_that_is_no_keyword_opens_a_walk_inside_an_import_alone() {
    let values = ["python3", "git"];
    for (matcher, constant, text, name) in [
        ("", "r#use", "let _ = r#use as TOOL;", "TOOL"),
        ("$use:ident", "r#use", "let _ = $use as TOOL;", "TOOL"),
        ("", "P", "let _ = r#use::P as T;", "T"),
        (
            "",
            "P",
            "use a::b;\n        let _ = <r#use::P as T>::run();",
            "T",
        ),
        ("$use:ident, $P:ident", "P", "let _ = r#use::$P as T;", "T"),
    ] {
        let (source, _) = started_under(matcher, constant, values, text, name);
        assert_eq!(launched(&source), [] as [&str; 0], "{text}");
    }
    for (matcher, constant, text) in [
        (
            "$($m:ident),+",
            "r#use",
            "use crate::{$($m)=>+, r#use as T};",
        ),
        ("$($P:ident),+", "P", "use crate::{$(r#use::$P as T)=>+};"),
        ("", "P", "let _ = stringify!(use a::b $(x) r#use::P as T);"),
        (
            "$($m:ident),+; $($n:ident)?",
            "P",
            "use crate::{$($m)=>+, r#use::P$(::$n)? as T};",
        ),
        ("$use:tt", "P", "$use crate::P as T;"),
        (
            "$($first:ident; $kw:ident)?",
            "P",
            "use $($first; $kw)? crate::r#use::P as T;",
        ),
        (
            "$($m:ident),*; $($n:ident)=>+",
            "r#use",
            "use crate::{$($m,);* $($n)=>+, r#use as T};",
        ),
        ("$($m:ident),*", "r#use", "$(use $m::);* r#use as T;"),
        ("$($use:tt)?", "P", "$($use crate::P as T;)?"),
    ] {
        let (source, start) = started_under(matcher, constant, values, text, "T");
        assert_eq!(launched(&source), [start], "{text}");
        let (source, _) = started_under(matcher, constant, ["git", "python3"], text, "T");
        assert_eq!(launched(&source), [] as [&str; 0], "{text}");
    }
    let start = "    Command::new(T);";
    for import in ["$use crate::P as T;", "$use ::module::P as T;"] {
        let source = |values: [&str; 2]| {
            format!(
                "const P: &str = \"{}\";\nconst OTHER: &str = \"{}\";\n\nmacro_rules! import \
                 {{\n    ($use:tt) => ({import});\n}}\n\nfn run() {{\n{start}\n}}\n",
                values[0], values[1]
            )
        };
        assert_eq!(launched(&source(values)), [start], "{import}");
        let harmless = source(["git", "python3"]);
        assert_eq!(launched(&harmless), [] as [&str; 0], "{import}");
    }
}

/// The `use` of a precise capture bound opens no import: the `use<>` of a function that
/// returns `impl Sized + use<>` holds a list in angle brackets, which the path of an import
/// never opens with. The control is a real import behind such a bound, which brings the
/// constant that names the interpreter under the name `TOOL`: the start by that name draws
/// its line, written by hand, and a reader that reads no import behind a capture bound
/// passes it. In the second source a cast by a name `r#use` stands behind the bound, in a
/// macro's call, beside a constant `r#use` that names the interpreter and a constant `TOOL`
/// that holds `git`: the start by `TOOL` draws no line. A reader that opens an import at
/// the bound's `use`, which lasts to the next `;`, takes the walk of that import up at the
/// name, reads the cast as a rename of the constant and refuses the source.
#[test]
fn the_use_of_a_capture_bound_opens_no_import() {
    let start = "    Command::new(TOOL);";
    let imported = format!(
        "const P: &str = \"python3\";\n\nfn f() -> impl Sized + use<> {{\n    use crate::P as \
         TOOL;\n{start}\n}}\n"
    );
    assert_eq!(launched(&imported), [start]);
    let cast = format!(
        "const r#use: &str = \"python3\";\nconst TOOL: &str = \"git\";\n\nfn f() -> impl Sized + \
         use<> {{\n    let _ = stringify!(r#use as TOOL);\n{start}\n}}\n"
    );
    assert_eq!(launched(&cast), [] as [&str; 0]);
}

/// A macro's parameter may be named by a raw identifier, and a call can fill a parameter
/// `$r#use` with the keyword as it fills `$use`: behind a `$` the word names the parameter,
/// whatever spells it. The first text is an import where the call gives the keyword: a start
/// by the name it brings draws its line, written by hand, and none with the values of the
/// two constants changed about. A reader that asks a parameter for the keyword's plain
/// spelling opens no import there and passes the start. The second text is a cast by the
/// parameter, with `as` directly behind it, and draws no line: a reader that opens an import
/// at every such parameter refuses it. The case reads its sources and runs none.
#[test]
fn a_parameter_named_by_the_raw_word_use_opens_an_import_as_the_plain_one_does() {
    let values = ["python3", "git"];
    let import = "$r#use crate::P as T;";
    let (source, start) = started_under("$r#use:tt", "P", values, import, "T");
    assert_eq!(launched(&source), [start]);
    let (source, _) = started_under("$r#use:tt", "P", ["git", "python3"], import, "T");
    assert_eq!(launched(&source), [] as [&str; 0]);
    let cast = "let _ = $r#use as TOOL;";
    let (source, _) = started_under("$r#use:ident", "r#use", values, cast, "TOOL");
    assert_eq!(launched(&source), [] as [&str; 0]);
}

/// A chain of renames brings the interpreter's constant under a new name at each link, and a
/// start by the chain's last name draws its line whatever order the links stand in: here in
/// the chain's order and in the reverse. A start by a name that no link brings draws none,
/// and neither start draws one where the chain's constant names `git`. Each line is written by
/// hand. A reader that follows a rename only where the `use` of the name it brings stands
/// ahead of it passes the start of the reverse order.
#[test]
fn a_start_by_the_last_name_of_a_chain_of_renames_draws_its_line_in_either_order() {
    let links: Vec<String> = (1..=8)
        .map(|link| format!("use A{} as A{link};\n", link - 1))
        .collect();
    let reverse: String = links.iter().rev().map(String::as_str).collect();
    for links in [links.concat(), reverse] {
        let source = |program: &str| {
            format!(
                "const A0: &str = \"{program}\";\nconst NOTE: &str = \"python3 -V\";\n{links}\nfn run() \
                 {{\n    Command::new(A8);\n    Command::new(A9);\n}}\n"
            )
        };
        assert_eq!(launched(&source("python3")), ["    Command::new(A8);"]);
        assert_eq!(launched(&source("git")), [] as [&str; 0]);
    }
}

/// A rename of a name spelled with a byte above 127 stands ahead of the other renames in the
/// reader's order, and the search for a name's renames runs behind it. The source holds one
/// such rename beside a chain of two others, and both starts draw their lines, written by
/// hand: the one by the chain's last name and the one by the name brought from the wide
/// name. A reader that searches the renames from the list's start loses the first line, and
/// one that orders the renames by their names' bytes alone loses the second. Neither start
/// draws a line where the constant names `git`.
#[test]
fn a_rename_of_a_wide_name_beside_a_chain_of_others_loses_neither_start() {
    let source = |program: &str| {
        format!(
            "const P: &str = \"{program}\";\nconst NOTE: &str = \"python3 -V\";\nuse m::Z\u{c9} as \
             X;\nuse P as T;\nuse T as U;\n\nfn run() {{\n    Command::new(U);\n    \
             Command::new(X);\n}}\n"
        )
    };
    assert_eq!(
        launched(&source("python3")),
        ["    Command::new(U);", "    Command::new(X);"]
    );
    assert_eq!(launched(&source("git")), [] as [&str; 0]);
}

/// A generic list behind `new` runs to the `>` that closes it: the `>` of an arrow and a `>`
/// inside braces close nothing. Each of the three lists holds such a `>` ahead of its end, the
/// third behind an alias that uses its parameter, and the start behind each draws its line,
/// written by hand: a reader that ends the list where the count of `<` and `>` alone ends it
/// finds no call behind that `>` and passes all three. The same lists ahead of a program that
/// is no interpreter draw no line, in a source that the reader reads for the name its
/// constant spells. A list with no such `>` draws its line under either reader. The last
/// source starts nothing: the count of `<` and `>` alone ends its list inside the braces,
/// ahead of a literal in parentheses, and that reading draws its line.
#[test]
fn a_generic_list_behind_new_runs_to_the_mark_that_closes_it() {
    let ahead = "type Named<F> = <F as Tool>::Arg;\nconst NOTE: &str = \"python3 -V\";\n\n";
    for list in [
        "<<fn() -> () as Tool>::Arg>",
        "<P<{ 1 > 0 }>>",
        "<Named<fn() -> ()>>",
    ] {
        let start = format!("    Command::new::{list}(\"python3\");");
        let source = format!("{ahead}fn run() {{\n{start}\n}}\n");
        assert_eq!(launched(&source), [start.as_str()], "{list}");
        let harmless = source.replace("(\"python3\")", "(\"git\")");
        assert_eq!(launched(&harmless), [] as [&str; 0], "{list}");
    }
    let plain = "    Command::new::<P<u8>>(\"python3\");";
    assert_eq!(launched(&format!("fn run() {{\n{plain}\n}}\n")), [plain]);
    let counted = "    Command::new::<{ a > (\"python3\") }>(x);";
    assert_eq!(
        launched(&format!("fn run() {{\n{counted}\n}}\n")),
        [counted]
    );
    // The second reading is taken where `Command` is the receiver, whatever path names it
    // inside its brackets, a group, two parameters or a repetition among its parts, and not
    // where it is a type argument of another receiver, whose
    // constructor starts nothing. Each list holds an arrow, so the count of `<` and `>` alone
    // finds no call behind it. That count refuses the last call, which holds no list behind
    // `new`.
    let list = "::new::<fn() -> u8>(\"python3\");";
    for (receiver, drawn) in [
        ("<std::process::Command>", true),
        ("<::std::process::Command>", true),
        ("<$crate::Command>", true),
        ("<<Runner as Tool>::Command>", true),
        ("<Holder::<u8>::Command>", true),
        ("<$root::$module::Command>", true),
        ("<Wrapper<u8>::Command>", true),
        ("<$($module::)+Command>", true),
        ("<$($module)::+::Command>", true),
        ("<$root$(::$module)*::Command>", true),
        ("Factory::<std::process::Command>", false),
        ("Pair::<u8, Command>", false),
        ("<&Command>", false),
        ("<&mut std::process::Command>", false),
        ("<*const Command>", false),
        ("<dyn Command>", false),
        ("<fn() -> Command>", false),
        ("<fn() -> std::process::Command>", false),
    ] {
        let start = format!("    {receiver}{list}");
        let expected = if drawn {
            vec![start.as_str()]
        } else {
            Vec::new()
        };
        let lines = launched(&format!("fn run() {{\n{start}\n}}\n"));
        assert_eq!(lines, expected, "{receiver}");
    }
    let other = "    Factory::<Command>::new(\"python3\");";
    assert_eq!(launched(&format!("fn run() {{\n{other}\n}}\n")), [other]);
    // The last six receivers are no path that ends in `Command`: a reference, a pointer, a
    // type behind `dyn` and a function pointer that returns the type name another type, whose
    // `new` starts nothing. A reader that takes any type in angle brackets that ends in the
    // word for the receiver refuses them, and one that tells such a type by its first piece
    // refuses the two function pointers. The three receivers ahead of the first control hold
    // a repetition of a macro's text, through which a call can spell the path: a reader that
    // asks each piece between the bracket and the word for a part of a path passes them.
    // With no list behind `new`, the count of `<` and `>` alone refuses such a call, and a
    // reader that reads no start behind a reference loses that line.
    let borrowed = "    <&Command>::new(\"python3\");";
    assert_eq!(
        launched(&format!("fn run() {{\n{borrowed}\n}}\n")),
        [borrowed]
    );
    // A group may stand at a source's first byte, directly ahead of a receiver. The source
    // of one line holds the reference of the list above behind such a group and draws no
    // line. The walk back from the receiver's `<` meets the `)` of the group, whose `(` is
    // the source's first piece: a reader that asks the piece ahead of that `(` for the `$`
    // of a repetition, where no piece stands, panics in a build with overflow checks.
    let first = format!("(a)<&Command>{list}\n");
    assert_eq!(launched(&first), [] as [&str; 0]);
}

/// A trait object is no path to `Command`, also where the trait's path opens with `::`:
/// `<dyn ::api::Command>` names the type `dyn ::api::Command`, and the `new` of that type
/// starts nothing. The list behind `new` holds an arrow, so the count of `<` and `>` alone
/// finds no call behind it and the receiver decides. The control is the call behind a path
/// receiver, which draws its line, written by hand. The call behind the trait object, and
/// the one behind a type that `impl` opens in its place, draw no line: a reader that takes
/// the word `dyn` or `impl` for the first word of a path refuses them.
#[test]
fn a_trait_object_whose_path_opens_with_two_colons_is_no_path_to_command() {
    let list = "::new::<fn() -> u8>(\"python3\");";
    let start = format!("    <std::process::Command>{list}");
    assert_eq!(
        launched(&format!("fn run() {{\n{start}\n}}\n")),
        [start.as_str()]
    );
    for receiver in ["<dyn ::api::Command>", "<impl ::api::Command>"] {
        let source = format!("fn run() {{\n    {receiver}{list}\n}}\n");
        assert_eq!(launched(&source), [] as [&str; 0], "{receiver}");
    }
}

/// A path to a constant may open with `::` or with a type in angle brackets, and a generic list
/// of it may hold an arrow, parentheses, braces or square brackets: the last word of the whole
/// qualified path names the constant. The first seven sources start the interpreter, and each
/// line is written by hand. A reader that asks a word for the argument's first piece passes
/// the first four and the sixth, one that takes the `>` of an arrow for the end of a list
/// passes the fifth, and one that reads no square bracket passes the seventh, whose `>>`
/// inside the brackets closes no list.
/// The last two are controls: the path's last word is another constant's, whatever word its
/// angle brackets hold, and a reader that takes any word of the path refuses them.
#[test]
fn the_last_word_of_a_whole_qualified_path_names_the_constant() {
    let held = "impl Tool for Runner {\n    const PROGRAM: &'static str = \"python3\";\n}\n";
    let default = "trait Tool {\n    const NAME: &'static str = \"python3\";\n}\n";
    let cases: [(&str, &str, &[&str]); 9] = [
        (
            held,
            "    Command::new(<Runner as Tool>::PROGRAM);",
            &["    Command::new(<Runner as Tool>::PROGRAM);"],
        ),
        (
            default,
            "    Command::new(<Runner>::NAME);",
            &["    Command::new(<Runner>::NAME);"],
        ),
        (
            default,
            "    Command::new(&<Runner as Tool>::NAME, );",
            &["    Command::new(&<Runner as Tool>::NAME, );"],
        ),
        (
            "extern crate self as tools;\n\npub const NAME: &str = \"python3\";\n",
            "    Command::new(::tools::NAME);",
            &["    Command::new(::tools::NAME);"],
        ),
        (
            "impl<T> Runner<T> {\n    const PROGRAM: &'static str = \"python3\";\n}\n",
            "    Command::new(Runner::<fn() -> u8>::PROGRAM);",
            &["    Command::new(Runner::<fn() -> u8>::PROGRAM);"],
        ),
        (
            held,
            "    Command::new(<Runner<{ N > 1 }> as Tool<(u8, fn(u8) -> u8)>>::PROGRAM);",
            &["    Command::new(<Runner<{ N > 1 }> as Tool<(u8, fn(u8) -> u8)>>::PROGRAM);"],
        ),
        (
            held,
            "    Command::new(<Runner<[u8; N >> 1]> as Tool>::PROGRAM);",
            &["    Command::new(<Runner<[u8; N >> 1]> as Tool>::PROGRAM);"],
        ),
        (held, "    Command::new(<Runner as Tool>::GIT);", &[]),
        (held, "    Command::new(<PROGRAM as Tool>::GIT);", &[]),
    ];
    // The case names every start whose source reads otherwise.
    let reads = |(declared, start, lines): &(&str, &str, &[&str])| {
        launched(&format!("{declared}\nfn run() {{\n{start}\n}}\n")) == *lines
    };
    let lost: Vec<&str> = cases
        .iter()
        .filter(|case| !reads(case))
        .map(|case| case.1)
        .collect();
    assert_eq!(lost, [] as [&str; 0]);
    // In a macro's text `$crate` opens a path as `crate` does. The first two starts are the
    // interpreter's, the second behind a `&` and through a module, and each line is written
    // by hand; the third is the control, a path to the constant of `git`. A reader that asks
    // a word or a `<` for the path's first piece passes the first two, and one that refuses
    // each path behind `$crate` refuses the third.
    let rooted = "pub const PROGRAM: &str = \"python3\";\npub const GIT: &str = \"git\";\n\nmacro_rules! \
                  go {\n    () => {\n        Command::new($crate::PROGRAM);\n        \
                  Command::new(&$crate::tools::PROGRAM);\n        Command::new($crate::GIT);\n    \
                  };\n}\n";
    assert_eq!(
        launched(rooted),
        [
            "        Command::new($crate::PROGRAM);",
            "        Command::new(&$crate::tools::PROGRAM);"
        ]
    );
}

/// A receiver in angle brackets that is no path to `Command` names another type, whose `new`
/// starts nothing. Behind such a receiver the count of `<` and `>` alone reads the list
/// behind `new`, and a list that it brings to the list's own end by a miscount shows no
/// start. The list of the sixth row holds a comparison in braces ahead of an arrow: the
/// count alone closes the `<` of the one at the `>` of the other and so reaches the `>`
/// at which the reading with the brackets and the arrow ends the list as well. Behind a
/// function pointer that returns the type, the call behind that list draws no line: a
/// reader that asks what the receiver is only where the two readings end the list apart
/// never asks here, and refuses it. The first five rows are controls, and each line is
/// written by hand. The list behind a path receiver draws its line, which a reader that
/// draws no line behind such a list passes. The list behind a type argument of another
/// receiver keeps its line: that receiver may be an alias of its argument, and a reader
/// that takes each receiver that is no path for another type passes a start. The list
/// behind `<$d m::Command>` keeps its line as well: the reader reads no path in two words
/// side by side, and a macro's call can spell one there, where `$d` stands for the `$` of
/// a macro that the text defines. So does the list behind `$($x)<* ::process::Command>`,
/// where the `<` separates the turns of a repetition and the `*` is its mark: a call can
/// give `<std ::process::Command>`. A reader that takes brackets for another type wherever
/// it reads no path in them, and not by the `&`, `*const`, `*mut`, `dyn`, `impl` or `fn`
/// that opens them, passes the first start, and one that takes a `*` alone for a pointer's
/// passes the second. And a list
/// that the count alone reads as the other reading does keeps its line behind the function
/// pointer: a reader that draws no line behind any list of such a receiver passes it.
///
/// The last row pins a limit and no goal. The reader reads a macro's call as the pieces
/// the source holds, so the reference ahead of the miscounted list draws no line inside a
/// call of `strip!` as outside one, though a macro of that name that drops the `&` makes a
/// start of it. A reader that expands such a call draws that line, and the sentence that
/// names the limit then goes with its row.
#[test]
fn a_list_ended_by_a_miscount_draws_no_line_behind_a_receiver_that_is_no_path() {
    let compared = "::new::<{ 1 < 2 }, fn() -> u8>(\"python3\");";
    let called = "::new::<{ 1 < 2 }, fn() -> u8>(\"python3\"));";
    for (receiver, list, drawn) in [
        ("<std::process::Command>", compared, true),
        ("Alias::<Command>", compared, true),
        ("<$d m::Command>", compared, true),
        ("$($x)<* ::process::Command>", compared, true),
        ("<fn() -> Command>", "::new::<u8>(\"python3\");", true),
        ("<fn() -> Command>", compared, false),
        ("strip!(<&std::process::Command>", called, false),
    ] {
        let start = format!("    {receiver}{list}");
        let expected: Vec<&str> = drawn.then_some(start.as_str()).into_iter().collect();
        let lines = launched(&format!("fn run() {{\n{start}\n}}\n"));
        assert_eq!(lines, expected, "{receiver}{list}");
    }
}

/// The compiler compares two identifiers in their composed form, so a name that ends in U+00C9
/// and one that ends in U+0045 U+0301 are one name, and the reader holds no table of composed
/// forms: a name spelled with a byte above 127 leaves open which name it is, and the finding is
/// kept. The first three sources start the interpreter, by a constant spelled in the other form
/// than its declaration, the other way round, and through a `use` that spells the name it
/// renames in the other form; each line is written by hand. A reader that compares names by
/// their bytes passes all three. The last source is the control: no constant of it holds the
/// interpreter's name, and a reader that refuses each start by such a name refuses it.
#[test]
fn a_name_spelled_above_byte_127_keeps_the_finding_where_its_identity_is_open() {
    let composed =
        "const CAF\u{c9}: &str = \"python3\";\n\nfn run() {\n    Command::new(CAFE\u{301});\n}\n";
    assert_eq!(launched(composed), ["    Command::new(CAFE\u{301});"]);
    let apart =
        "const CAFE\u{301}: &str = \"python3\";\n\nfn run() {\n    Command::new(CAF\u{c9});\n}\n";
    assert_eq!(launched(apart), ["    Command::new(CAF\u{c9});"]);
    let renamed = "mod fixture {\n    pub const CAF\u{c9}: &str = \"python3\";\n}\n\nuse \
                   fixture::CAFE\u{301} as TOOL;\n\nfn run() {\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(renamed), ["    Command::new(TOOL);"]);
    let harmless = "const CAF\u{c9}: &str = \"git\";\nconst NAME: &str = \"python3 -V\";\n\nfn run() {\n    \
                    Command::new(CAFE\u{301});\n}\n";
    assert_eq!(launched(harmless), [] as [&str; 0]);
    // Each of the reader's three tests of a byte above 127 decides one source alone. U+212A,
    // the Kelvin sign, composes to the letter `K`, so each start here is the interpreter's,
    // and each line is written by hand: a start spelled so beside a constant `K`, a start by
    // `K` beside a constant spelled so, and a `use` that spells the name it renames so. A
    // reader that holds a name spelled so open only at the start passes the second, one that
    // holds it open only at the constant passes the first, and one that reads the name ahead
    // of an `as` by its bytes passes the third.
    let wide_start = "const K: &str = \"python3\";\n\nfn run() {\n    Command::new(\u{212a});\n}\n";
    assert_eq!(launched(wide_start), ["    Command::new(\u{212a});"]);
    let wide_constant =
        "const \u{212a}: &str = \"python3\";\n\nfn run() {\n    Command::new(K);\n}\n";
    assert_eq!(launched(wide_constant), ["    Command::new(K);"]);
    let wide_rename = "mod fixture {\n    pub const K: &str = \"python3\";\n}\n\nuse fixture::\u{212a} as \
                       TOOL;\n\nfn run() {\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(wide_rename), ["    Command::new(TOOL);"]);
    // The control of the third: the same `use` in a source where no constant holds the
    // interpreter's name. A reader that takes a name renamed from one spelled so for the
    // interpreter's, whatever the source's constants hold, refuses it.
    let wide_harmless = "mod fixture {\n    pub const K: &str = \"git\";\n}\nconst NAME: &str = \"python3 \
                         -V\";\n\nuse fixture::\u{212a} as TOOL;\n\nfn run() {\n    Command::new(TOOL);\n}\n";
    assert_eq!(launched(wide_harmless), [] as [&str; 0]);
}

/// A fault shows a line within a bound and counts the bytes it leaves out. The line holds 31
/// bytes of code and 20 tabs, 51 bytes in all, which is within the bound of 64; written out,
/// each tab is two bytes, so the line would take 71. Sixteen tabs fit behind the code, and four
/// bytes are left out. A writer that escapes the whole line shows all twenty. The finding is
/// the rule's own of a source that holds the line, so its line is one that was charged.
#[test]
fn a_fault_shows_a_line_within_its_bound_and_counts_the_bytes_it_leaves_out() {
    let code = "    Command::new(\"python3\"); //";
    let source = format!("{code}{}\n", "\t".repeat(20));
    let held = findings(b"crates/a/src/b.rs", Some(source.as_bytes()));
    let fault = format!(
        "crates/a/src/b.rs: the line of Rust source names a Python interpreter as a program to \
         start: {code}{} [4 more bytes]",
        "\\t".repeat(16)
    );
    let mut room = u64::MAX;
    assert_eq!(
        faults_within(&held, &[], 64, &mut { usize::MAX }, &mut room),
        Ok(vec![fault])
    );
    // A line within the bound is shown whole, as `faults` shows it.
    let short = [launching("crates/a/src/b.rs", code)];
    assert_eq!(
        faults_within(&short, &[], 64, &mut { usize::MAX }, &mut room),
        Ok(faults(&short, &[]))
    );
}

/// A fault shows its path within the bound as it shows its line: the path here is 4,999 letters
/// and `.py`, 5,002 bytes, of which the fault shows the first 4,096 and counts 906 left out. A
/// writer that escapes the path whole shows all of it.
#[test]
fn a_fault_shows_a_path_within_its_bound_and_counts_the_bytes_it_leaves_out() {
    let path = format!("{}.py", "b".repeat(4_999));
    let fault = format!(
        "{} [906 more bytes]: the file's name is a Python file's",
        "b".repeat(4_096)
    );
    assert_eq!(faults(&[Finding::Named(path.into_bytes())], &[]), [fault]);
}

/// A gained row shows its path within the bound as a fault of the tree does: the path here is
/// 5,000 letters, of which the row shows the first 4,096 and counts 904 left out. The line is
/// written by hand. A writer that escapes a gained row's path whole shows all of it.
#[test]
fn a_gained_row_shows_its_path_within_the_bound_and_counts_the_bytes_it_leaves_out() {
    let list = [("b".repeat(5_000), "python3 x".to_owned())];
    let fault = format!(
        "{} [904 more bytes]: the port list holds a row that the first parent's list lacks: \
         python3 x",
        "b".repeat(4_096)
    );
    let mut room = u64::MAX;
    assert_eq!(
        no_python::gained(&list, &[], &mut { usize::MAX }, &mut room),
        Ok(vec![fault])
    );
}

/// The fault lines of a run are charged to one room as they are written: a line takes its
/// bytes, the three words of its `String` and 32 bytes for the allocator's record. The two
/// lines here are written by hand, and a room of their charges holds both, to the byte; with
/// one byte less the lines pass it. A writer that charges its lines to nothing gives both
/// under any room.
#[test]
fn the_fault_lines_of_a_run_are_charged_to_its_room() {
    let found = [
        Finding::Named(b"a.py".to_vec()),
        Finding::Interpreter(b"bin/run".to_vec()),
    ];
    let lines = [
        "a.py: the file's name is a Python file's",
        "bin/run: the file's first line names a Python interpreter",
    ];
    let charge = |line: &str| (line.len() + 3 * size_of::<usize>() + 32) as u64;
    let mut room = charge(lines[0]) + charge(lines[1]);
    assert_eq!(
        faults_within(&found, &[], 64, &mut { usize::MAX }, &mut room),
        Ok(lines.map(str::to_owned).to_vec())
    );
    assert_eq!(room, 0);
    let mut room = charge(lines[0]) + charge(lines[1]) - 1;
    assert_eq!(
        faults_within(&found, &[], 64, &mut { usize::MAX }, &mut room),
        Err(Spent::Room)
    );
}

/// The line of a tree whose lists read from port lists pass their room, as the tool writes it
/// behind its name.
pub(super) const LISTS_FULL: &str = "the rows read from port lists for one tree and the lists \
                                     made of them take more than the 134217728 bytes the rule \
                                     holds, or the memory for them is refused";

/// The lists read from a port list are charged to one room ahead of their growth: the rows, the
/// view that the verdict makes of them and the count of them. The list here holds three rows,
/// one of them twice, with 38 bytes of paths and lines. Its rows ask once for 32 slots of two
/// `String`s, three words each, and for each row's two buffers, 32 bytes each for the
/// allocator's record beside the row's bytes. The view asks once for 32 slots of two `&str`, two
/// words each, and the count for 32 slots of two slices and a count, five words. A room of those
/// requests holds the lists to the byte and gives the verdict that the list gives with no room:
/// the three lines of the tree take the three rows, the row that stands twice among them. With
/// one byte less the count does not fit, and with one byte less than the rows' own charge the
/// rows do not: each has no verdict, in the one line that names the bound. A reader that charges
/// a list to nothing gives the verdict under each of the three rooms and leaves the first as it
/// was given.
#[test]
fn the_lists_read_from_a_port_list_are_charged_to_their_room() {
    let source = "pub const LEFT: &[(&str, &str)] = &[\n    (\"a.sh\", r#\"python3 x\"#),\n    \
                  (\"a.sh\", r#\"python3 x\"#),\n    (\"b.sh\", r#\"python y\"#),\n];\n";
    let found = vec![
        starting("a.sh", "python3 x"),
        starting("b.sh", "python y"),
        starting("a.sh", "python3 x"),
    ];
    let list = Some(source.as_bytes().to_vec());
    let held = Held { found, list };
    let judged = |mut spare: usize| {
        let rows = no_python::rows(&held, &mut spare)?.expect("the tree holds a list");
        let faults = no_python::verdict(&held, &rows, &mut spare, &mut { u64::MAX })?;
        Ok::<_, String>((faults, spare))
    };
    let word = size_of::<usize>();
    let rows = 32 * 6 * word + 3 * 2 * 32 + 38;
    let lists = 32 * 4 * word + 32 * 5 * word;
    assert_eq!(judged(rows + lists), Ok((Vec::new(), 0)));
    assert_eq!(judged(rows + lists - 1), Err(LISTS_FULL.to_owned()));
    assert_eq!(judged(rows - 1), Err(LISTS_FULL.to_owned()));
}

/// The comparison with a first parent counts a row as often as it stands, and its count of the
/// parent's rows is charged to the room of the lists: one request of 32 slots of two `&str` and
/// a count, five words. A list that holds a row twice and one other row, against a parent that
/// holds each once, draws one line, for the second copy, in a room of that request to the byte,
/// and no result with one byte less. A parent that holds the row twice draws no line from a list
/// that holds it once, and none from one that holds it twice. The line is written by hand. A
/// count that merges two equal rows of the parent into a count of one draws a line for the
/// second copy of the last list, and one that charges nothing gives the line under any room.
#[test]
fn a_row_that_stands_twice_counts_twice_against_a_first_parent_within_the_room_of_its_count() {
    let row = |path: &str, line: &str| (path.to_owned(), line.to_owned());
    let (twice, other) = (row("a.sh", "python3 x"), row("b.sh", "python y"));
    let list = [twice.clone(), twice.clone(), other.clone()];
    let gained = |list: &[(String, String)], parent: &[(String, String)], mut spare: usize| {
        let faults = no_python::gained(list, parent, &mut spare, &mut { u64::MAX })?;
        Ok::<_, Spent>((faults, spare))
    };
    let count = 32 * 5 * size_of::<usize>();
    let fault = "a.sh: the port list holds a row that the first parent's list lacks: python3 x";
    let once = [twice.clone(), other];
    assert_eq!(gained(&list, &once, count), Ok((vec![fault.to_owned()], 0)));
    assert_eq!(gained(&list, &once, count - 1), Err(Spent::Listed));
    assert_eq!(gained(&list[..1], &list, count), Ok((Vec::new(), 0)));
    assert_eq!(gained(&list, &list, count), Ok((Vec::new(), 0)));
}

/// The pieces of a source and the lists the reader makes of them are held to one limit in
/// bytes, which counts the room the reader asks for them: for the pieces 32 slots at the first
/// request, each of four words, one for the piece's offset, two for its bytes and one for its
/// kind. The source here has 14 pieces, so that request is its only one for pieces. Its one
/// finding asks for two lists more, 32 offsets of one word each and 32 lines of two words
/// each. A source that the search ahead of the reader selects gives its line where the limit
/// holds the three requests, to the byte, and no list where it does not: a reader that charges
/// its lists to nothing gives the line at the pieces' own request, and one that charges its
/// pieces to nothing gives it under any limit. A source that the search does not select needs
/// no piece and no list. A second source asks for the lists of constants, of renamed names
/// and of names as well.
#[test]
fn a_source_whose_pieces_pass_the_limit_has_no_list_of_lines() {
    let source = b"fn run() {\n    Command::new(\"python3\");\n}\n";
    let line: &[u8] = b"    Command::new(\"python3\");";
    let first = 32 * 4 * size_of::<usize>();
    let lists = 32 * size_of::<usize>() + 32 * 2 * size_of::<usize>();
    assert_eq!(launches(source, 1 << 16), Some(vec![line]));
    assert_eq!(launches(source, first + lists), Some(vec![line]));
    assert_eq!(launches(source, first + lists - 1), None);
    assert_eq!(launches(source, first), None);
    assert_eq!(launches(source, first - 1), None);
    assert_eq!(launches(source, 8), None);
    assert_eq!(launches(b"fn run() {}\n", 8), Some(Vec::new()));
    // A source that asks for each list once: a constant that holds the interpreter's name, a
    // `use` that renames it and a start by the new name. Its 30 pieces fit the first request,
    // and beside the offsets and the lines it asks for 32 constants of three words each, 32
    // renamed pairs of four and 32 names of two, and for the search of the constant's value
    // 32 entries of one word and 32 more each for the braces and for the round brackets that
    // wait for the one that opens them. The limit holds the nine requests to the byte:
    // a reader that charges one of its lists to nothing gives the line with one byte less.
    let renamed =
        b"const P: &str = \"python3\";\nuse m::P as T;\nfn run() {\n    Command::new(T);\n}\n";
    let start: &[u8] = b"    Command::new(T);";
    let all = first + lists + 32 * (3 + 4 + 2 + 1 + 1 + 1) * size_of::<usize>();
    assert_eq!(launches(renamed, all), Some(vec![start]));
    assert_eq!(launches(renamed, all - 1), None);
}

/// A start whose argument opens a group that never closes, and a generic list behind `new`
/// that never closes, draw no line and hide none: the start ahead of them and the start
/// behind them, whose own group closes, each draw theirs.
#[test]
fn a_group_that_never_closes_draws_no_line_and_hides_no_start_beside_it() {
    let open = "    Command::new(<A\n    Command::new::<A\n".repeat(3);
    let source = format!(
        "const PY: &str = \"python3\";\n\nfn run() {{\n    Command::new(\"python3\");\n{open}    \
         Command::new(<R as Tool>::PY);\n}}\n"
    );
    assert_eq!(
        launched(&source),
        [
            "    Command::new(\"python3\");",
            "    Command::new(<R as Tool>::PY);"
        ]
    );
}

/// The matching of a source's brackets holds, for each piece, the index behind the group it
/// opens by the count of `<` and `>` alone and by the brackets and the arrow, and 0 where it
/// opens none or its group never closes. In the first list the plain count ends the group of
/// the first `<` at the `>` inside the braces, and the other reading passes the braces and the
/// arrow and ends it at the last `>`. In the second the plain count never ends the group of
/// the first `<`, since the inner `<` takes the one `>`, and the other reading never ends the
/// group of the inner `<`, which meets a `)` that no bracket of its own opens.
///
/// The third list is 32 starts whose argument opens a group that never closes, each a word, a
/// `(` and a `<`: 96 pieces and no group that closes. The matching asks for a piece five times
/// at the most, 480 calls here. A matcher that walks on from each `<` to the last piece asks,
/// for the plain count alone, for the 3 pieces of each start behind it: 3 times 31 + 30 + ... +
/// 1, which is 1,488 calls. Each list holds every piece to its five: the `)` of the second
/// is asked for five times. A matcher that asks for the piece ahead of each piece of a walk
/// from a `<`, for the `-` of an arrow, and not behind a `>` alone, stays within the 480
/// calls and asks for that `)` a sixth time.
#[test]
fn the_matching_of_brackets_asks_for_each_piece_a_bounded_number_of_times() {
    let matching = |marks: &[u8]| {
        let mut asked = vec![0; marks.len()];
        let mark = |index: usize| {
            asked[index] += 1;
            marks[index]
        };
        let ends = matched(marks.len(), mark, &mut { usize::MAX }).expect("the room holds it");
        assert!(asked.iter().all(|&times| times <= 5), "{asked:?}");
        (ends, asked.iter().sum::<usize>())
    };
    let (ends, _) = matching(b"<{>}->>");
    assert_eq!(ends[..2], [[3, 7], [0, 4]]);
    assert_eq!(ends[2..], [[0, 0]; 5]);
    let (ends, _) = matching(b"<(<)>");
    assert_eq!(ends, [[0, 5], [0, 4], [5, 0], [0, 0], [0, 0]]);
    let starts = [0, b'(', b'<'].repeat(32);
    let (ends, calls) = matching(&starts);
    assert_eq!(ends, [[0, 0]; 96]);
    assert!(calls <= 5 * 96, "{calls} calls for 96 pieces");
}

/// The search for a constant's value is recorded for every piece in one reading of the
/// pieces: the index of the first `=`, `;` or `{` outside square brackets from there, and
/// the count of the pieces where none follows. The eight lists are worked by hand. In the
/// first a `;` inside square brackets ends the search from inside them and none from ahead
/// of them, and a `]` that closes nothing is passed. In the second a `{` behind a word and a
/// `!` is passed with its group, and a `{` behind a word alone ends the search. In the third
/// a `(` behind a word and a `!` is passed with its group, and a `(` behind a word alone is
/// no mark of the search, which ends at the `=` inside it. In the fourth the group of such
/// a `(` holds a `=`, a literal that names the interpreter, written `p`, and a `;`, and the
/// search from ahead of the group ends at that `=`; the entry of that `;` is the `=` behind
/// the group and the entry of the literal the group's `(`, also where a word stands between
/// the `;` and the group's `)`, as the fifth
/// list holds, and where another call's group stands around the declaration, as the sixth
/// holds: the entries stay those of the inner group. In the seventh the `(` of a
/// macro's call never closes, since the inner `(` takes the one `)`, and the search reads on
/// inside the call. In the eighth the outer `[` never closes, so the search from it and from
/// ahead of it meets nothing.
///
/// The last list is 32 declarations whose square bracket never closes, each two words, a
/// `:` and a `[`: 128 pieces and no end of a search. `valued` asks for a piece once, for up
/// to two pieces ahead of a `{` and of a `(` that a `)` closes, and for the second piece
/// behind a `=`: three times the pieces at the most, 384 calls here. A reader that
/// walks the search anew from each piece asks for the 128 pieces behind
/// the first, the 127 behind the second and so on, more than 8,000 calls.
///
/// Whether a literal names the interpreter is asked once at the most for each piece, in
/// every list. Three more lists are worked by hand for it. In the first 32 calls stand
/// around one value, one inside the other: a reader that asks at the `(` of each call asks
/// 32 times. In the second a call stands around the value twice, each with a group in
/// square brackets ahead that holds a call around a value of its own, so the search from
/// each outer `(` ends at the inner value behind a question about another: a reader that
/// remembers its last answer alone asks three times for the inner value. In the third the
/// literal names no interpreter and two calls reach its `=`, the inner one over a `]` of
/// the outer group. The `=` are kept in a list that the room pays for: a call around one
/// value takes the room of three lists of 32 indexes and has no result with a byte less,
/// which a reader that keeps the `=` in a list it charges to nothing passes. And a `=`
/// that no `)` stands behind asks nothing: a reader that asks at every `=` asks once.
/// A `=` directly ahead of the `)` that waits asks nothing either. In the last list a call
/// holds a `=` alone, `named` holds for every piece and `kind` fails behind the last one: a
/// reader that asks about the two pieces behind each such `=` asks `named` about the `)`
/// and `kind` about a piece that the list has not.
#[test]
fn the_search_for_a_constant_s_value_asks_for_each_piece_a_bounded_number_of_times() {
    let within = |kinds: &[u8], mut room: usize| {
        let mut calls = 0;
        let mut judged = vec![0; kinds.len()];
        let kind = |index: usize| {
            calls += 1;
            match kinds[index] {
                b'p' => 0,
                byte => byte,
            }
        };
        let named = |index: usize| {
            judged[index] += 1;
            kinds[index] == b'p'
        };
        let stops = valued(kinds.len(), kind, named, &mut room)?;
        assert!(judged.iter().all(|&times| times <= 1), "{judged:?}");
        Some((stops, calls, judged.iter().sum::<usize>()))
    };
    let valuing = |kinds: &[u8]| within(kinds, usize::MAX).expect("the room holds it");
    let (stops, ..) = valuing(b"a:[a;a]=\0;");
    assert_eq!(stops, [7, 7, 7, 4, 4, 7, 7, 7, 9, 9]);
    let (stops, ..) = valuing(b"a:a!{=}=\0;a{=}");
    assert_eq!(stops, [7, 7, 7, 7, 7, 5, 7, 7, 9, 9, 11, 11, 12, 14]);
    let (stops, ..) = valuing(b"a:a!(=)=\0;a(=)");
    assert_eq!(stops, [7, 7, 7, 7, 7, 5, 7, 7, 9, 9, 12, 12, 12, 14]);
    let (stops, ..) = valuing(b"a:a!(=p;)=\0;");
    assert_eq!(stops, [5, 5, 5, 5, 5, 5, 4, 9, 9, 9, 11, 11]);
    let (stops, ..) = valuing(b"a:a!(=p;a)=\0;");
    assert_eq!(stops, [5, 5, 5, 5, 5, 5, 4, 10, 10, 10, 10, 12, 12]);
    let (stops, ..) = valuing(b"a!(a:a!(=p;)=\0;)");
    let nested = [8, 8, 8, 8, 8, 8, 8, 8, 8, 7, 12, 12, 12, 14, 14, 16];
    assert_eq!(stops, nested);
    let (stops, ..) = valuing(b"a!((=)");
    assert_eq!(stops, [4, 4, 4, 4, 4, 6]);
    let (stops, ..) = valuing(b"[a[=]");
    assert_eq!(stops, [5, 5, 5, 3, 5]);
    let declared = b"aa:[".repeat(32);
    let (stops, calls, _) = valuing(&declared);
    assert_eq!(stops, [128; 128]);
    assert!(calls <= 3 * 128, "{calls} calls for 128 pieces");
    let around = [b"a!(".repeat(32), b"=p;".to_vec(), b")".repeat(32)].concat();
    let (stops, _, judged) = valuing(&around);
    assert_eq!(stops, [vec![96; 97], vec![95, 131], vec![131; 32]].concat());
    assert_eq!(judged, 1);
    let (stops, _, judged) = valuing(b"a!([a!(=p;)]a!([a!(=p;)]a!(=p;)))");
    let turned = [
        [27, 27, 27, 27, 7, 7, 7, 7, 6, 27, 27, 27].as_slice(),
        &[27, 27, 27, 27, 19, 19, 19, 19, 18, 27, 27, 27],
        &[27, 27, 27, 27, 26, 33, 33, 33, 33],
    ];
    assert_eq!(stops, turned.concat());
    assert_eq!(judged, 3);
    let (stops, _, judged) = valuing(b"a!([a!([]]=\0;))");
    assert_eq!(
        stops,
        [15, 15, 15, 10, 15, 15, 15, 10, 10, 10, 10, 12, 12, 15, 15]
    );
    assert_eq!(judged, 1);
    let room = 3 * 32 * size_of::<usize>();
    let (stops, ..) = within(b"a!(=p;)", room).expect("three lists of 32 indexes hold it");
    assert_eq!(stops, [3, 3, 3, 3, 2, 7, 7]);
    assert_eq!(within(b"a!(=p;)", room - 1), None);
    assert_eq!(valuing(b"a:=p"), (vec![2, 2, 2, 4], 4, 0));
    let alone = b"a!(=)";
    let stops = valued(5, |index| alone[index], |_| true, &mut { usize::MAX });
    assert_eq!(stops, Some(vec![5, 5, 5, 3, 5]));
}

/// A source of declarations whose square bracket never closes has its verdict. The source
/// here is a comment that spells the interpreter's path, so that the reader cuts the source
/// into its pieces, 1,000 such declarations, a `=` and the interpreter's absolute path behind
/// them, and a start on a line of its own. The `=` stands inside the brackets, so no
/// declaration has a value, and the start draws the one line, written by hand. A reader that
/// takes a bracket which never closes for one that hides nothing gives the last declaration
/// the path as its value and draws that line as well. With 120,000 such declarations the
/// search that walks on from each of them ran for longer than the tool waits for a reply.
#[test]
fn a_source_of_declarations_whose_bracket_never_closes_has_its_verdict() {
    let start = "Command::new(\"python3\");";
    let source = format!(
        "// \"/python3\"\n{}= \"/usr/bin/python3\";\n{start}\n",
        "const A: [ ".repeat(1_000)
    );
    assert_eq!(launched(&source), [start]);
}

/// A raw literal ends at the first quote that as many marks follow as open it, and the count
/// of the marks behind a quote stops at the first byte that is none. The four bodies are
/// worked by hand: a literal with no mark ends at its first quote; one with two marks passes
/// a quote that one mark follows and ends at the next; a body that ends one mark short never
/// closes; and a quote behind a quote is passed. The fifth body is 100 quotes behind 100
/// marks, which never closes: `quoted` asks for each byte once and once more behind the
/// quote ahead of it, 200 calls at the most. A reader that counts the literal's marks behind
/// every quote asks for the 99 bytes behind the first, the 98 behind the second and so on,
/// 5,050 calls with the quotes themselves.
#[test]
fn the_end_of_a_raw_literal_asks_for_each_byte_twice_at_the_most() {
    let ending = |body: &[u8], marks: usize| {
        let mut calls = 0;
        let byte = |at: usize| {
            calls += 1;
            body[at]
        };
        (quoted(body.len(), marks, byte), calls)
    };
    assert_eq!(ending(b"ab\"cd", 0).0, 2);
    assert_eq!(ending(b"a\"#b\"##c", 2).0, 4);
    assert_eq!(ending(b"a\"#", 2).0, 3);
    assert_eq!(ending(b"\"\"#", 1).0, 1);
    let (end, calls) = ending(&[b'"'; 100], 100);
    assert_eq!(end, 100);
    assert!(calls <= 2 * 100, "{calls} calls for 100 bytes");
}

/// A source whose raw literal opens with many marks and holds many quotes has its verdict.
/// The literal here opens with 1,000 marks and holds 1,001 quotes ahead of the quote that
/// closes it, behind a comment that spells the interpreter's path, so that the reader cuts
/// the source into its pieces. The start behind the literal draws its line, written by
/// hand. A reader that ends the literal at a quote with fewer marks behind it reads the
/// start as the text of another literal and draws no line. With 150,000 marks and as many
/// quotes, the count of every mark behind every quote ran for longer than the tool waits
/// for a reply.
#[test]
fn a_source_of_a_raw_literal_of_many_marks_and_quotes_has_its_verdict() {
    let start = "Command::new(\"python3\");";
    let marks = "#".repeat(1_000);
    let quotes = "\"".repeat(1_002);
    let source = format!("// \"/python3\"\nr{marks}\"{quotes}{marks};\n{start}\n");
    assert_eq!(launched(&source), [start]);
}

/// The matching is charged to the room of the source's lists. This source has 22 pieces, so
/// its pieces take their first request of 32 slots of four words, and its one start asks where
/// the generic list behind `new` ends: the matching takes 32 slots of two words, and the
/// finding 32 offsets of one word and 32 lines of two. The limit holds the four requests to
/// the byte: a reader that charges the matching to nothing gives the line with one byte less.
#[test]
fn a_source_whose_matching_passes_the_limit_has_no_list_of_lines() {
    let source = b"fn run() {\n    Command::new::<P<u8>>(\"python3\");\n}\n";
    let line: &[u8] = b"    Command::new::<P<u8>>(\"python3\");";
    let first = 32 * 4 * size_of::<usize>();
    let lists = 32 * (2 + 1 + 2) * size_of::<usize>();
    assert_eq!(launches(source, first + lists), Some(vec![line]));
    assert_eq!(launches(source, first + lists - 1), None);
}

/// The words that may end the path of a `use` with a repetition, what the `)` of each open
/// repetition restores, and the piece that opens each group are lists of the source's room.
/// This source asks for each of them: its `use` holds a repetition ahead of the name it
/// renames, and the receiver of its start stands in angle brackets ahead of a list whose
/// arrow the two readings end apart. Its 47 pieces take the reader's second request for
/// pieces, 63 slots of four words. The search for the constant's value takes 64 slots of
/// one word and 32 each for the braces and for the round brackets, the constant 32 slots of
/// three words, the rename 32 pairs of four, the words that may end the path 32 slots of
/// two, the restores 32 of five, the matching 64 slots of two, the names 32 of two, the
/// openers 64 of one, and the finding 32 offsets of one word and 32 lines of two. The limit
/// holds the requests to the byte: a reader that puts a word, a restore or an opener behind
/// its list with no charge gives the line with one byte less.
#[test]
fn the_lists_of_a_use_with_a_repetition_are_charged_to_the_source_s_room() {
    let source = b"const P: &str = \"python3\";\nuse $($m::)*P as T;\nfn run() {\n    \
                   <Command>::new::<fn() -> u8>(T);\n}\n";
    let line: &[u8] = b"    <Command>::new::<fn() -> u8>(T);";
    let pieces = 63 * 4 + 64 + 32 * 2;
    let lists = 32 * (3 + 4 + 2 + 5 + 2) + 64 * 2 + 64 + 32 * (1 + 2);
    let all = (pieces + lists) * size_of::<usize>();
    assert_eq!(launches(source, all), Some(vec![line]));
    assert_eq!(launches(source, all - 1), None);
}

/// The lists that the reader makes for a declaration whose first search ends at the `=` of
/// a binding, and for a start behind a receiver that is no path, are lists of the source's
/// room, and no other declaration asks for them. The first source declares a constant
/// whose type holds a binding in angle brackets and starts the interpreter by it. Its 26
/// pieces take the first request of 32
/// slots of four words. The first search for the constant's value takes 32 entries of one
/// word and 32 more each for the braces and for the round brackets that wait; the second
/// takes as many again and 32 for the square brackets that wait, since the `>` of the type
/// stands as one in its view. The matching takes 32 slots of two words and the piece that
/// opens each group 32 of one, the constant 32 slots of three words, the names 32 of two,
/// and the finding 32 offsets of one word and 32 lines of two. The second source declares
/// a static of a generic type whose value is a call, beside a start by a literal: its
/// first search ends at the declaration's own `=`, and its 26 pieces, one search, one
/// constant and one finding take the same requests less the second search, the matching,
/// the openers and the names. A reader that searches a second time for every declaration
/// whose value is no literal gives no list at that limit. In the third source a
/// function pointer stands ahead of a list that the count of `<` and `>` alone ends by a
/// miscount, and no line is drawn. Its 37 pieces take the reader's second request, 63
/// slots of four words; the matching takes 64 slots of two words, and the piece that opens
/// each group and the count of the `<` that the two readings close apart 64 slots of one
/// word each. Each limit holds its requests to the byte: a reader that charges the second
/// record of the search, the matching made for it, the openers or that count to nothing
/// gives its list with one byte less.
#[test]
fn the_lists_of_a_second_search_and_of_a_miscounted_list_are_charged_to_the_source_s_room() {
    let word = size_of::<usize>();
    let bound = b"const P: Foo<A = B> = \"python3\";\nfn run() {\n    Command::new(P);\n}\n";
    let line: &[u8] = b"    Command::new(P);";
    let searches = 32 * 3 + 32 * 4;
    let lists = 32 * (2 + 1 + 3 + 2) + 32 * (1 + 2);
    let all = (32 * 4 + searches + lists) * word;
    assert_eq!(launches(bound, all), Some(vec![line]));
    assert_eq!(launches(bound, all - 1), None);
    let plain = b"static M: Foo<u8> = make();\nfn run() {\n    Command::new(\"python3\");\n}\n";
    let start: &[u8] = b"    Command::new(\"python3\");";
    let all = (32 * 4 + 32 * 3 + 32 * 3 + 32 * (1 + 2)) * word;
    assert_eq!(launches(plain, all), Some(vec![start]));
    assert_eq!(launches(plain, all - 1), None);
    let miscounted =
        b"fn run() {\n    <fn() -> Command>::new::<{ 1 < 2 }, fn() -> u8>(\"python3\");\n}\n";
    let all = (63 * 4 + 64 * 2 + 64 + 64) * word;
    assert_eq!(launches(miscounted, all), Some(Vec::new()));
    assert_eq!(launches(miscounted, all - 1), None);
}

/// `spread` takes each rename once, whatever order the renames stand in. The chain here is
/// 32 renames, each of which brings the name that the one ahead of it brought another under,
/// given in the chain's order and in the reverse, and `spread` reaches all 33 names from the
/// first. Its count of reads is bounded by hand: one read of the first rename, which brings
/// no name spelled above 127; for each of the 33 names one binary search of 32 sorted renames,
/// six reads at the most, and one read of the rename behind those it takes; and one read of
/// each of the 32 renames it takes. That is 1 + 33 * 7 + 32 = 264 reads. A reader that
/// searches only the names known at the start of a pass reaches one name a pass and reads
/// every rename in each of its 33 passes, 1,056 reads.
///
/// A ring of two renames brings each of two names under the other. `spread` takes each of
/// them once and ends: the name it reaches a second time finds its rename taken. The room
/// holds the list's first request of 32 names, so a reader that takes a rename as often as
/// its name is reached spends it and gives no list.
#[test]
fn the_names_spread_along_a_chain_of_renames_with_a_bounded_number_of_reads() {
    let names: Vec<String> = (0..=32).map(|link| format!("A{link:02}")).collect();
    let names: Vec<&[u8]> = names.iter().map(String::as_bytes).collect();
    let links: Vec<(&[u8], &[u8])> = names.windows(2).map(|pair| (pair[0], pair[1])).collect();
    let reverse: Vec<_> = links.iter().rev().copied().collect();
    for mut renamed in [links, reverse] {
        let mut reached = vec![names[0]];
        let read = spread(&mut reached, &mut renamed, &mut { usize::MAX });
        let read = read.expect("the room holds the names");
        reached.sort_unstable();
        assert_eq!(reached, names);
        assert!(read <= 264, "{read} reads of 32 renames");
    }
    let (first, second) = (b"A".as_slice(), b"B".as_slice());
    let mut ring = [(first, second), (second, first)];
    let mut reached = vec![first];
    let mut room = 32 * 2 * size_of::<usize>();
    assert!(spread(&mut reached, &mut ring, &mut room).is_some());
    assert_eq!(reached, [first, second, first]);
}

/// The list of names holds one entry for each rename taken and is charged to the room of the
/// source's lists. This source brings its one constant under one new name 32 times. Its 182
/// pieces, 8 of the constant, 5 of each `use` and 14 of the function, take the reader's
/// fourth request for pieces, 246 slots of four words. The constant takes 32 slots of three
/// words, the 32 renames 32 pairs of four, and the finding 32 offsets of one word and 32
/// lines of two. The names are the constant's and 32 entries of the new name, 33 in all, which
/// pass the 32 slots of two words of the first request and take as many again. The search
/// for the constant's value takes one word for each piece, 256 slots in four requests, and
/// 32 slots of one word each for the braces and for the round brackets that wait for the
/// one that opens them. The limit holds the requests to the byte: a reader that holds each
/// name once gives the line with the room of the second request less.
#[test]
fn a_source_whose_names_pass_the_limit_has_no_list_of_lines() {
    let renames = "use P as T;\n".repeat(32);
    let source =
        format!("const P: &str = \"python3\";\n{renames}fn run() {{\n    Command::new(T);\n}}\n");
    let line: &[u8] = b"    Command::new(T);";
    let all = (246 * 4 + 32 * (3 + 4 + 1 + 2) + 64 * 2 + 256 + 32 * 2) * size_of::<usize>();
    assert_eq!(launches(source.as_bytes(), all), Some(vec![line]));
    assert_eq!(launches(source.as_bytes(), all - 1), None);
}

/// A dense source: one `use` that renames a name 300,000 times, 2,300,000 semicolons and one
/// start of the interpreter, 2,900,016 pieces in all. On a 64-bit host a piece's slot is 32
/// bytes. The reader asks for 32 slots, then for 63, and from there for twice the last less
/// two, so its last request within the 134,217,728 bytes of one source stands at 3,997,698
/// slots, which holds these pieces and leaves 6,291,392 bytes. A renamed pair is 32 bytes and
/// the list of them doubles from 32, so its request for 262,144 pairs, which the 131,073rd
/// rename makes, comes to 8,388,608 bytes and passes what is left.
#[cfg(target_pointer_width = "64")]
pub(super) fn dense() -> String {
    let renames = " as a".repeat(300_000);
    let marks = ";".repeat(2_300_000);
    format!("use a{renames}{marks}\nfn run() {{\n    Command::new(\"python3\");\n}}\n")
}

/// The lists that the reader makes of a source's pieces are charged to the limit on the
/// pieces, so `findings` gives the cause for the dense source and no list: its pieces fit the
/// limit and its renamed names pass what the pieces leave. A reader that charges its lists to
/// nothing gives the one line of the start.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_dense_source_whose_lists_pass_the_limit_has_no_list_of_findings() {
    let spent = no_python::findings(b"src/dense.rs", Some(dense().as_bytes()));
    assert_eq!(spent, Err(Spent::Scratch));
}

#[test]
fn a_line_of_rust_source_that_names_the_interpreter_is_a_fault_whatever_the_port_list_holds() {
    let line = "    let child = Command::new(\"python3\").spawn();";
    let held = [launching("crates/a/src/b.rs", line)];
    let fault = format!(
        "crates/a/src/b.rs: the line of Rust source names a Python interpreter as a program to \
         start: {line}"
    );
    assert_eq!(faults(&held, &[]), [fault.as_str()]);
    let row = format!(
        "crates/a/src/b.rs: the port list names a line the file does not hold; remove its row \
         from the list: {line}"
    );
    assert_eq!(faults(&held, &[("crates/a/src/b.rs", line)]), [fault, row]);
}
