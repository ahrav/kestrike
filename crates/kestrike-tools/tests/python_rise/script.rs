//! These cases cover Python detection outside `.py` files: lines that start a Python
//! interpreter, a first line that names one, and a new shell file.

use kestrike_tools::tools::python_rise::{
    EXCEPTIONS, Kind, NAMES_PYTHON, faults as script_faults, kind, starts,
};

use super::exceptions::unnamed;
use super::history::{excepting, faults, judged, row};
use crate::scan_research_artifacts::Repo;

const FLOW: &str = ".github/workflows/checks.yml";
const LANE: &str = "scripts/lane.sh";

fn held(name: &str) -> (Repo, String) {
    let repo = Repo::new(name);
    let base = repo.commit(&[
        (
            FLOW,
            "jobs:\n  a:\n    steps:\n      - run: python3 scripts/a.py\n",
        ),
        (
            LANE,
            "#!/usr/bin/env bash\nset -e\npython3 -I scripts/a.py\n",
        ),
    ]);
    (repo, base)
}

fn rise(from: u64, to: u64) -> String {
    format!("the commit raises the lines that start a Python interpreter from {from} to {to}")
}

#[test]
fn a_line_starts_a_python_interpreter_where_it_holds_the_word_outside_a_comment() {
    for line in [
        "python3 scripts/a.py",
        "python scripts/a.py",
        "  python3 -I scripts/a.py --check",
        "      - run: python3 scripts/a.py",
        "        run: python3 -c 'print(1)'",
        "exec python3 \"$@\"",
        "if ! python3 scripts/a.py; then",
        "count=$(python3 -c 'print(1)')",
        "count=`python3 -c 'print(1)'`",
        "cat list | python3 -",
        "true && python3 scripts/a.py",
        "PYTHONPATH=. python3 scripts/a.py",
        "/usr/bin/python3 scripts/a.py",
        "sudo -n env python3.12 scripts/a.py",
        "PYTHON=python3",
        "\"${PYTHON:-python3}\" scripts/a.py",
        "(python3 scripts/a.py)",
        "python2.7 old.py",
        "python",
        "dnf install -y python3",
        "echo \"needs python3.\"",
        "run: ./tool # then python3",
        "$python scripts/a.py",
        "\tpython3\tscripts/a.py",
        "x python3\r",
    ] {
        assert!(starts(line.as_bytes()), "{line:?}");
    }
    for line in [
        "",
        "# python3 scripts/a.py",
        "   # run python3 here",
        "\t#python3",
        "#!/usr/bin/env python3",
        "bash scripts/tool.sh python-rise --base \"$BASE\"",
        "uses: actions/setup-python@v5",
        "dnf install -y python3-devel python3.12-libs",
        "cargo test -- python_lines::",
        "cat .python-version",
        "open https://www.python.org/",
        "Python scripts/a.py",
        "PYTHON3 scripts/a.py",
        "./scripts/a.py",
        "micropython main.py",
        "pythonic",
        "python3x",
        "ipython3 -c 1",
        "pypy3 scripts/a.py",
        "\"$PY\" scripts/a.py",
    ] {
        assert!(!starts(line.as_bytes()), "{line:?}");
    }
}

#[test]
fn a_file_s_kind_is_read_from_its_path_and_its_first_line() {
    let none = Kind::default();
    let shell = Kind {
        shell: true,
        ..none
    };
    let python = Kind {
        python: true,
        ..none
    };
    let counted = |starts: u64, of: Kind| Kind { starts, ..of };
    for (path, held, read) in [
        ("a.sh", "", shell),
        (
            "a.sh",
            "python3 a.py\n# python3\npython3\n",
            counted(2, shell),
        ),
        ("tools/run", "#!/bin/sh\npython3 a.py\n", counted(1, shell)),
        ("tools/run", "#!/usr/bin/env bash\n", shell),
        ("tools/run", "#! /usr/bin/env -S bash -e\n", shell),
        ("tools/run", "#!/usr/bin/env -i PATH=/bin dash\n", shell),
        ("tools/run", "#!/bin/zsh -f\r\n", shell),
        ("tools/run", "#!/bin/sh", shell),
        // A piece of the first line, split at white space, `/`, `=` and quote marks, ends in `sh`.
        ("tools/run", "#!/usr/bin/env -S bash -e\n", shell),
        ("tools/run", "#!/usr/bin/env 'bash'\n", shell),
        ("tools/run", "#!/usr/bin/env -S FOO='a b' bash\n", shell),
        (
            "tools/run",
            "#!/usr/bin/env -S ruby --with-ksh=yes\n",
            shell,
        ),
        ("tools/run", "#!/opt/zsh/bin/tool\n", shell),
        (
            "tools/run",
            "#!/usr/bin/env -iSbash\npython3 a.py\n",
            counted(1, shell),
        ),
        // Refused by design: `wish` ends in `sh`.
        ("tools/run", "#!/usr/bin/wish\n", shell),
        ("tools/run", "#!/usr/bin/env -S ruby --flush\n", shell),
        ("tools/run", "#!/bin/SH\n", none),
        ("tools/run", "#!/usr/share/shed/tool\n", none),
        ("tools/run", "#!/usr/bin/python3\nimport os\n", python),
        ("tools/run", "#!/usr/bin/env python3\n", python),
        ("tools/run", "#!/usr/bin/env python\n", python),
        ("tools/run", "#!/usr/bin/env -S python3.12 -u\n", python),
        (
            "tools/run",
            "#!/usr/bin/env -S -u PYTHONPATH python3\n",
            python,
        ),
        (
            "tools/run",
            "#!/usr/bin/env -u PYTHONPATH python3\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env -C /tmp python3\n", python),
        (
            "tools/run",
            "#!/usr/bin/env --unset PYTHONPATH python3\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env --chdir /tmp python3\n", python),
        ("tools/run", "#!/usr/bin/env -P /usr/bin python3\n", python),
        (
            "tools/run",
            "#!/usr/bin/env -uPYTHONPATH --unset=HOME python3\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env -Spython3 -u\n", python),
        ("tools/run", "#!/usr/bin/env -SFOO=bar python3\n", python),
        (
            "tools/run",
            "#!/usr/bin/env -S-u PYTHONPATH python3\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env -S-i bash\n", shell),
        ("tools/run", "#!/usr/bin/env -S/usr/bin/python3\n", python),
        // The letters `python` anywhere behind `#!` name a Python interpreter, in any case.
        ("tools/run", "#!/usr/bin/env -S python3 -I\n", python),
        (
            "tools/run",
            "#!/usr/bin/env --split-string=python3 -I\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env -S 'python3' -I\n", python),
        ("tools/run", "#!/usr/bin/env -S 'python3 -I'\n", python),
        (
            "tools/run",
            "#!/usr/bin/env --split-string='python3 -I'\n",
            python,
        ),
        ("tools/run", "#!/usr/bin/env -S FOO='a b' python3\n", python),
        ("tools/run", "#!/usr/bin/env -S python'3'\n", python),
        ("tools/run", "#!/usr/bin/env -iSpython3\n", python),
        ("tools/run", "#!/usr/bin/env 'python3'\n", python),
        ("tools/run", "#!/usr/bin/env -SFOO=python3 ruby\n", python),
        ("tools/run", "#!/usr/bin/env -u python3 ruby\n", python),
        ("tools/run", "#!/opt/python3/bin/ruby\n", python),
        ("tools/run", "#!/usr/bin/Python3\n", python),
        ("tools/run", "#!/usr/bin/env -S PyThOn\n", python),
        // Refused by design: the letters stand in the program's path.
        ("tools/run", "#!/opt/pythonista/bin/tool\n", python),
        ("tools/run", "#!/usr/bin/env -S 'pyth on3'\n", none),
        (
            "tools/run",
            "#!/usr/bin/env --split-string='bash' -e\n",
            shell,
        ),
        ("tools/run", "#!/usr/bin/env --split-string=\n", none),
        ("tools/run", "#!/usr/bin/env -S -C /tmp bash\n", shell),
        ("tools/run", "#!/usr/bin/env -u ENV sh\n", shell),
        ("tools/run", "#!/usr/bin/env --chdir /tmp dash\n", shell),
        ("tools/run", "#!/usr/bin/env -Sbash -e\n", shell),
        ("tools/run", "#!/usr/bin/env -C sh perl\n", shell),
        ("tools/run", "#!/usr/bin/env -u\n", none),
        ("tools/run", "#!/usr/bin/env -S\n", none),
        ("tools/run", "#!/opt/python3/bin/python3.12", python),
        (
            "tools/run",
            "#!/usr/bin/perl\nsystem('python3 a.py');\n",
            counted(1, none),
        ),
        (
            "tools/run",
            "#!/usr/bin/env node\npython3 a.py\n",
            counted(1, none),
        ),
        (
            "tools/run",
            "#!/usr/bin/env\npython3 a.py\n",
            counted(1, none),
        ),
        ("tools/run", "#! \npython3 a.py\n", none),
        ("tools/run", "#!\npython3 a.py\n", none),
        (
            "src/lib.rs",
            "#![allow(dead_code)]\n// python3 a.py\nconst A: &str = \"python3 a.py\";\n",
            none,
        ),
        (
            "src/lib.rs",
            "#![cfg(feature = \"python\")]\nconst A: &str = \"python3 a.py\";\n",
            none,
        ),
        (
            "src/lib.rs",
            "#! [allow(dead_code)]\nconst A: &str = \"python3 a.py\";\n",
            none,
        ),
        ("tools/run", "#!/usr/bin/env ruby\n", none),
        ("tools/run", "#!/bin/shell\n", none),
        ("tools/run", "\n#!/bin/sh\npython3 a.py\n", none),
        ("tools/run", " #!/bin/sh\n", none),
        ("tools/run", "python3 a.py\n", none),
        ("notes.md", "Run `python3 a.py`.\n", none),
        (
            ".github/workflows/a.yml",
            "run: python3 a.py\n",
            counted(1, none),
        ),
        (
            ".github/actions/b/action.yaml",
            "run: |\n  python3 a\n  python b\n",
            counted(2, none),
        ),
        (".github/CODEOWNERS", "python3 a.py\n", none),
        ("docs/.github/a.yml", "run: python3 a.py\n", none),
        ("a.yml", "run: python3 a.py\n", none),
        ("a.sh.txt", "python3 a.py\n", none),
    ] {
        assert_eq!(
            kind(path.as_bytes(), Some(held.as_bytes())),
            read,
            "{path} {held:?}"
        );
    }
    assert_eq!(
        kind(b"a.sh", None),
        shell,
        "an entry that is no regular file"
    );
    assert_eq!(kind(b"tools/run", None), none);
}

#[test]
fn a_file_fails_by_what_it_newly_is_and_an_exception_lifts_all_but_a_python_first_line() {
    let none = Kind::default();
    let shell = Kind {
        shell: true,
        ..none
    };
    let python = Kind {
        python: true,
        ..none
    };
    let two = Kind { starts: 2, ..shell };
    let one = Kind { starts: 1, ..shell };
    let added = "the commit adds a shell file".to_owned();
    for (new, old, found) in [
        (none, none, vec![]),
        (shell, shell, vec![]),
        (none, shell, vec![]),
        (two, two, vec![]),
        (shell, two, vec![]),
        (python, python, vec![]),
        (shell, none, vec![added.clone()]),
        (two, shell, vec![rise(0, 2)]),
        (two, one, vec![rise(1, 2)]),
        (two, none, vec![added.clone(), rise(0, 2)]),
        (python, none, vec![NAMES_PYTHON.to_owned()]),
        (shell, python, vec![added.clone()]),
    ] {
        assert_eq!(script_faults(new, old, false), found, "{new:?} {old:?}");
        let kept: Vec<String> = found
            .into_iter()
            .filter(|fault| fault == NAMES_PYTHON)
            .collect();
        assert_eq!(
            script_faults(new, old, true),
            kept,
            "named: {new:?} {old:?}"
        );
    }
}

#[test]
fn a_workflow_line_or_a_shell_line_that_starts_python_fails() {
    let (repo, base) = held("starts");
    let flow = repo.commit(&[(
        FLOW,
        "jobs:\n  a:\n    steps:\n      - run: python3 scripts/a.py\n      - run: python3 scripts/b.py\n",
    )]);
    let lane = repo.commit(&[(
        LANE,
        "#!/usr/bin/env bash\nset -e\npython3 -I scripts/a.py\nexec python3 scripts/b.py\n",
    )]);
    assert_eq!(
        faults(&repo, &base, &lane),
        [
            format!("{flow} {FLOW}: {}{}", rise(1, 2), unnamed(FLOW)),
            format!("{lane} {LANE}: {}{}", rise(1, 2), unnamed(LANE)),
        ]
    );
    let swapped = repo.commit(&[
        (
            FLOW,
            "jobs:\n  a:\n    steps:\n      - run: python3 scripts/c.py\n      # python3 is gone\n      - run: bash scripts/tool.sh python-rise --base HEAD^1\n",
        ),
        (LANE, "#!/usr/bin/env bash\necho done\n"),
    ]);
    let read = judged(&repo, &lane, &swapped).expect("the range has a verdict");
    assert_eq!(
        (read.commits, read.files, read.faults),
        (1, 0, Vec::new()),
        "a line replaced by another, a comment, a tool's name and a removed line raise no count"
    );
}

#[test]
fn a_line_that_starts_python_passes_where_the_base_names_the_file() {
    let repo = Repo::new("starts-named");
    let base = repo.commit(&[
        (FLOW, "jobs: {}\n".to_owned()),
        (EXCEPTIONS, excepting(&[FLOW, "tools/new.sh"])),
    ]);
    let head = repo.commit(&[
        (FLOW, "jobs:\n  a:\n    steps:\n      - run: python3 a.py\n"),
        ("tools/new.sh", "python3 a.py\n"),
        ("tools/other.sh", "true\n"),
    ]);
    assert_eq!(
        faults(&repo, &base, &head),
        [format!(
            "{head} tools/other.sh: the commit adds a shell file{}",
            unnamed("tools/other.sh")
        )]
    );
}

#[test]
fn a_first_line_that_names_a_python_interpreter_fails_under_every_exception() {
    let repo = Repo::new("first-line");
    let held = row("tools/held.py");
    let base = repo.commit(&[
        ("tools/old", "#!/usr/bin/env python3\nprint(1)\n".to_owned()),
        ("tools/text", "print(1)\n".to_owned()),
        ("tools/held.py", "print(1)\n".to_owned()),
        (held.as_str(), "1\n".to_owned()),
        (
            EXCEPTIONS,
            excepting(&["tools/named", "tools/text", "tools/held.py"]),
        ),
    ]);
    let added = repo.commit(&[
        ("tools/run", "#!/usr/bin/env python3\nprint(1)\n"),
        ("tools/named", "#!/usr/bin/python3\n"),
    ]);
    let turned = repo.commit(&[("tools/text", "#!/usr/bin/env python3\nprint(1)\n")]);
    repo.commit(&[("tools/old", "#!/usr/bin/env python3\nprint(1)\nprint(2)\n")]);
    repo.commit(&[(held.as_str(), "0\n")]);
    let rowed = repo.commit(&[(held.as_str(), "#!/usr/bin/env python3\nprint(1)\n")]);
    let line = |commit: &str, path: &str| format!("{commit} {path}: {NAMES_PYTHON}");
    assert_eq!(
        faults(&repo, &base, &rowed),
        [
            line(&added, "tools/named"),
            line(&added, "tools/run"),
            line(&turned, "tools/text"),
            line(&rowed, &held),
        ],
        "the file whose first line named Python at the first parent changes freely, and so \
         does the count in the row file of a named path"
    );
}

#[test]
fn an_entry_for_a_python_file_lifts_no_fault_of_its_row_file_as_a_shell_file() {
    let repo = Repo::new("row-shell");
    let held = row("tools/held.py");
    let base = repo.commit(&[
        ("tools/held.py", "print(1)\n".to_owned()),
        (held.as_str(), "1\n".to_owned()),
        (EXCEPTIONS, excepting(&["tools/held.py"])),
    ]);
    let kept = repo.commit(&[(held.as_str(), "0\n")]);
    let turned = repo.commit(&[(held.as_str(), "#!/bin/sh\npython3 tools/held.py\n")]);
    assert_eq!(faults(&repo, &base, &kept), [] as [String; 0]);
    assert_eq!(
        faults(&repo, &base, &turned),
        [
            format!(
                "{turned} {held}: the commit adds a shell file{}",
                unnamed(&held)
            ),
            format!("{turned} {held}: {}{}", rise(0, 1), unnamed(&held)),
        ],
        "the entry names the Python file, and its row file is a path the base does not name"
    );
}

#[test]
fn a_new_shell_file_fails_and_a_shell_file_of_the_first_parent_changes_freely() {
    let (repo, base) = held("shell");
    repo.write(b"tools/plain", b"echo one\n");
    let target = repo.blob(b"lane.sh");
    repo.stage("120000", &target, b"scripts/link.sh");
    let added = repo.commit(&[
        ("tools/new.sh", ""),
        ("tools/run", "#!/bin/sh\necho one\n"),
        ("tools/plain", "echo one\n"),
        ("tools/ruby", "#!/usr/bin/env ruby\n"),
    ]);
    let changed = repo.commit(&[
        (LANE, "set -e\necho two\n"),
        ("tools/run", "#!/usr/bin/env bash\necho two\n"),
        ("tools/new.sh", "#!/bin/sh\n"),
        ("tools/plain", "#!/bin/dash\necho one\n"),
    ]);
    repo.git(&["mv", LANE, "scripts/moved.sh"]);
    let moved = repo.commit(&[] as &[(&str, &str)]);
    let shell = |commit: &str, path: &str| {
        format!(
            "{commit} {path}: the commit adds a shell file{}",
            unnamed(path)
        )
    };
    assert_eq!(
        faults(&repo, &base, &moved),
        [
            shell(&added, "scripts/link.sh"),
            shell(&added, "tools/new.sh"),
            shell(&added, "tools/run"),
            shell(&changed, "tools/plain"),
            shell(&moved, "scripts/moved.sh"),
        ],
        "a link under a shell name, a file that gains a shell's first line and a renamed shell \
         file are new shell files"
    );
}

/// Git reports a link that becomes a regular file over the same blob as a type change with
/// equal object ids. The link is read by its path and the regular file by its bytes.
#[test]
fn a_link_that_becomes_a_regular_file_over_the_same_blob_is_judged() {
    let repo = Repo::new("retyped");
    let python = repo.blob(b"#!/usr/bin/env python3\nprint(1)\n");
    let shell = repo.blob(b"#!/bin/sh\npython3 a.py\n");
    let plain = repo.blob(b"echo one\n");
    repo.stage("120000", &python, b"tools/py");
    repo.stage("120000", &python, b"tools/named");
    repo.stage("120000", &shell, b"tools/sh");
    repo.stage("100644", &plain, b"tools/plain");
    let base = repo.commit(&[(EXCEPTIONS, excepting(&["tools/named"]))]);
    repo.stage("100755", &python, b"tools/py");
    repo.stage("100755", &python, b"tools/named");
    repo.stage("100644", &shell, b"tools/sh");
    repo.stage("100755", &plain, b"tools/plain");
    let head = repo.commit(&[] as &[(&str, &str)]);
    assert_eq!(
        repo.git(&["diff-tree", "-r", "--name-status", &base, &head]),
        "T\ttools/named\nM\ttools/plain\nT\ttools/py\nT\ttools/sh",
        "Git lists each path, three as a change of type"
    );
    assert_eq!(
        faults(&repo, &base, &head),
        [
            format!("{head} tools/named: {NAMES_PYTHON}"),
            format!("{head} tools/py: {NAMES_PYTHON}"),
            format!(
                "{head} tools/sh: the commit adds a shell file{}",
                unnamed("tools/sh")
            ),
            format!("{head} tools/sh: {}{}", rise(0, 1), unnamed("tools/sh")),
        ],
        "the file whose mode alone changes between two regular modes holds no fault"
    );
}
