use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Stdio};

use super::report::{Host, Ran, captured, command, vacant};
use super::{USAGE, answer};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::genmc::case::tests::socket_at;
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::json_field::replay_support::{
    OPEN_INPUT, Row, replay, rerun_with_open_input, with_row,
};

/// The tool's ending on a row's words, with the row's directory as the summary's working
/// directory, the row's `env` as its environment and the stand-ins of the row's `bin/` as the
/// commands it starts. A row was recorded with no commit of its run: its evidence gets the one that
/// the row's `git` prints, so that the run is of the checkout that prints it, and none where that
/// `git` gives none.
pub(super) fn ended(row: &Row<'_>) -> Result<String, Stop> {
    ended_on(row, &row.words())
}

/// `ended_on` is [`ended`] on `words` in the place of the row's.
fn ended_on(row: &Row<'_>, words: &[OsString]) -> Result<String, Stop> {
    let environ: Environ = std::env::vars_os().collect();
    let run = |words: &[&OsStr]| {
        let stand_in = row.dir.join("bin").join(words[0]);
        let mut started = vec![stand_in.as_os_str()];
        started.extend(&words[1..]);
        command(row.dir, &environ, &started)
    };
    let host = Host {
        top: row.dir,
        env: &|name| row.env(name).map(OsString::from),
        run: &run,
    };
    if words[0] == "report" {
        let git = run(&[OsStr::new("git")])?;
        if git.code == 0 {
            ran_at(&row.dir.join("evidence"), &words[1], git.stdout.trim());
        }
    }
    answer(words, &host)
}

/// `ran_at` records in `evidence` that the run of `lane` was of `commit`.
fn ran_at(evidence: &Path, lane: &OsStr, commit: &str) {
    let (name, text) = run_of(lane, commit);
    fs::write(evidence.join(name), text).expect("the run's commit is written");
}

/// `run_of` is the file in which `lane` or its judge records the commit of a run, and its text for `commit`.
fn run_of(lane: &OsStr, commit: &str) -> (&'static str, String) {
    if lane == "quint" {
        ("receipt.json", format!(r#"{{"revision": "{commit}"}}"#))
    } else {
        ("commit.txt", format!("{commit}\n"))
    }
}

fn nowhere() -> Host<'static> {
    Host {
        top: Path::new("."),
        env: &|_| None,
        run: &|_| panic!("a refused command line starts no command"),
    }
}

/// Each recorded row holds the summary file an inline program of the lane script left under
/// Python 3.9.25 for a scan's report and exit, and the tool's word for the same report leaves
/// the same bytes there and ends alike.
#[test]
fn each_recorded_summary_holds_the_program_s_lines() {
    replay(include_str!("recorded.json"), ended);
}

#[test]
fn a_scan_that_ended_with_another_exit_than_0_is_red_whatever_its_report_credits() {
    let scratch = Scratch::new("scan-heading");
    let report = scratch.0.join("report.json");
    let credited = r#"{"credited": true, "machine": "aarch64", "executable": "/t/kestrike-9f"}"#;
    fs::write(&report, credited).expect("the report is written");
    for (word, title) in [
        ("barriers", "Barrier scan"),
        ("tag-compare", "Tag comparison inspection"),
    ] {
        for (exit, verdict) in [("0", "credited"), ("120", "red"), ("-1", "red")] {
            let summary = scratch.0.join(format!("{word}{exit}.md"));
            let args = [
                word.as_ref(),
                report.as_os_str(),
                summary.as_os_str(),
                exit.as_ref(),
            ];
            let args: Vec<OsString> = args.into_iter().map(OsStr::to_owned).collect();
            answer(&args, &nowhere()).expect("the summary is written");
            let written = fs::read_to_string(&summary).expect("the summary");
            let heading = format!("### {title}: {verdict} (exit {exit})\n");
            assert!(written.starts_with(&heading), "{word}: {written}");
        }
    }
}

#[test]
fn a_command_line_of_another_form_is_refused_with_the_usage() {
    for words in [
        &[][..],
        &["barriers"],
        &["barriers", "report.json", "summary.md"],
        &["tag-compare", "report.json", "summary.md", "0", "1"],
        &["scan", "report.json", "summary.md", "0"],
        &["report", "workspace", "evidence"],
        &["report", "workspace", "evidence", "", "more"],
    ] {
        let args: Vec<OsString> = words.iter().map(OsString::from).collect();
        assert_eq!(
            answer(&args, &nowhere()),
            Err(Stop::exit(2, USAGE)),
            "{words:?}"
        );
    }
}

/// Each recorded row holds what the lane script's summary program printed under Python 3.9.25
/// for a lane, its evidence directory and its module, with stand-ins for `git`, for the
/// launcher's `select-tests inventory` and for `cargo`, and the tool's `report` word prints the
/// same bytes and ends alike, but for the sentences that [`recorded_summaries`] replaces.
#[test]
fn each_recorded_lane_summary_prints_the_program_s_lines() {
    replay(&recorded_summaries(), ended);
}

/// `recorded_summaries` is the recorded document with the tool's own words in the place of two
/// sentences of the program. In the two rows of an architecture lane the program called each witness
/// line a kernel's count, and the tool names a case's verdict beside it. In the row whose `git` fails
/// the program printed the one word `unknown`, and the tool says what is not known.
fn recorded_summaries() -> String {
    const SENTENCES: [(&str, &str, usize); 2] = [
        (
            "each kernel's count and detected predicate in its witness line; release-build code",
            "a row's witness line names either its kernel's count and detected predicate, or the verdict its case read; release-build code",
            2,
        ),
        (
            r"- revision unknown\n",
            r"- revision unknown: the run recorded no commit, and this checkout's commit is not known\n",
            1,
        ),
    ];
    let mut recorded = include_str!("report_recorded.json").to_owned();
    for (program, tool, rows) in SENTENCES {
        assert_eq!(recorded.matches(program).count(), rows, "{program}");
        recorded = recorded.replace(program, tool);
    }
    recorded
}

/// A case's first output line stands behind its name on the start line, where a witness anchored at
/// the line's start is not found in the whole line. The summary prints that witness alone, without the
/// case's name, prints a witness on a line of its own as it stands, and prints no output that no
/// witness of the lane matches.
#[test]
fn a_witness_behind_a_case_s_name_prints_alone() {
    let name = "isa-aarch64: the architecture lane's lines";
    let printed = with_row(include_str!("report_recorded.json"), name, |row| {
        let run = "test a::b ... isa: sha2-two ran 12 times; aarch64 sha2=true\n\
                   isa: crc32 ran 40 times\n\
                   ok\n\
                   test a::c ... isa: sha2-two ran 0 times; aarch64 sha2=true\n\
                   ok\n\
                   test a::d ... ok\n";
        fs::write(row.dir.join("evidence/run.txt"), run).expect("the run is written");
        ended(row).expect("the summary prints")
    });
    let witnesses: Vec<&str> = printed
        .lines()
        .filter(|line| line.contains("isa: ") || line.contains("a::"))
        .collect();
    assert_eq!(
        witnesses,
        [
            "- isa: sha2-two ran 12 times; aarch64 sha2=true",
            "- isa: crc32 ran 40 times",
        ],
        "{printed}"
    );
}

/// A silent case's outcome line is libtest's own. A witness that is libtest's verdict word finds no
/// output there, and it finds the same word on a line of its own.
#[test]
fn an_outcome_line_holds_no_witness_behind_the_case_s_name() {
    let name = "isa-aarch64: the architecture lane's lines";
    let printed = |run: &str| {
        with_row(include_str!("report_recorded.json"), name, |row| {
            let inventory = row.dir.join("inventory.json");
            let text = fs::read_to_string(&inventory).expect("the inventory reads");
            let witness = r"^isa: crc32 ran (?:[1-9]\\d*) times$";
            assert_eq!(text.matches(witness).count(), 1);
            fs::write(&inventory, text.replace(witness, "^ok$")).expect("the inventory is written");
            fs::write(row.dir.join("evidence/run.txt"), run).expect("the run is written");
            let printed = ended(row).expect("the summary prints");
            printed.lines().filter(|line| *line == "- ok").count()
        })
    };
    assert_eq!(printed("test a::b ... ok\n"), 0);
    assert_eq!(printed("test a::b ... a line\nok\n"), 1);
}

#[test]
fn a_failed_open_reads_as_no_failure_only_in_an_evidence_directory_with_no_entry_at_the_name() {
    let scratch = Scratch::new("vacant");
    let evidence = scratch.0.join("evidence");
    let path = evidence.join("failure.txt");
    let held = |code: i32| vacant(&evidence, &path, &std::io::Error::from_raw_os_error(code));
    let mut read = vec![("no evidence directory", held(libc::ENOENT))];
    fs::write(&evidence, "").expect("the file at the evidence path is written");
    read.push(("a file at the evidence path", held(libc::ENOTDIR)));
    fs::remove_file(&evidence).expect("the file at the evidence path is removed");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    read.push(("a directory with no entry at the name", held(libc::ENOENT)));
    read.push(("that directory and a denied open", held(libc::EACCES)));
    fs::write(&path, "a refusal\n").expect("the failure is written");
    read.push(("an entry behind an open's ENOENT", held(libc::ENOENT)));
    read.push(("an entry behind an open's ENOTDIR", held(libc::ENOTDIR)));
    fs::remove_file(&path).expect("the failure is removed");
    std::os::unix::fs::symlink(evidence.join("absent"), &path).expect("the link is made");
    read.push(("a link to an absent name", held(libc::ENOENT)));
    assert_eq!(
        read,
        [
            ("no evidence directory", false),
            ("a file at the evidence path", false),
            ("a directory with no entry at the name", true),
            ("that directory and a denied open", false),
            ("an entry behind an open's ENOENT", false),
            ("an entry behind an open's ENOTDIR", false),
            ("a link to an absent name", false),
        ]
    );
}

#[test]
fn a_refused_read_behind_a_lane_s_heading_ends_the_summary_with_no_line_printed() {
    const LINK: &str = "Too many levels of symbolic links (os error 40)";
    const SPECIAL: &str = "it is no regular file";
    const SOCKET: &str = " it is no regular file";
    let rows = [
        ("rc11: credited with pins", "evidence/pins.txt", LINK),
        (
            "miri: credited with controls and pins",
            "evidence/controls.txt",
            LINK,
        ),
        (
            "search: a search lane prints its witness and bound lines",
            "evidence/run.txt",
            LINK,
        ),
        (
            "asan: credited with its envelope",
            "evidence/qualified.json",
            LINK,
        ),
        (
            "qemu: credited with its guest and envelope",
            "evidence/guest.json",
            LINK,
        ),
        (
            "genmc: credited for the pr profile",
            "verification/genmc/expected.json",
            SPECIAL,
        ),
        (
            "asan: credited with its envelope",
            "evidence/qualified.json",
            SOCKET,
        ),
        (
            "qemu: credited with its guest and envelope",
            "evidence/guest.json",
            SOCKET,
        ),
    ];
    for (name, file, reason) in rows {
        let ended = with_row(include_str!("report_recorded.json"), name, |row| {
            let path = row.dir.join(file);
            let credited = ended(row).expect("the recorded row prints its lines");
            assert!(credited.starts_with("### "), "{name}: {credited}");
            fs::remove_file(&path).expect("the file is removed");
            if reason == SOCKET {
                socket_at(&path);
            } else {
                std::os::unix::fs::symlink("/dev/null", &path).expect("the link is made");
            }
            (path, ended(row))
        });
        let (path, ended) = ended;
        let reason = reason.trim_start();
        assert_eq!(
            ended,
            Err(Stop::refused(format!("{}: {reason}", path.display()))),
            "{name}"
        );
    }
}

#[test]
fn a_read_buffer_that_finds_no_room_behind_a_lane_s_heading_ends_the_summary_with_no_line_printed()
{
    let rows = [
        ("rc11: credited with pins", "evidence/pins.txt"),
        (
            "asan: credited with its envelope",
            "evidence/qualified.json",
        ),
        (
            "genmc: credited for the pr profile",
            "verification/genmc/expected.json",
        ),
    ];
    for (name, file) in rows {
        let (path, ended) = with_row(include_str!("report_recorded.json"), name, |row| {
            let path = row.dir.join(file);
            let credited = ended(row).expect("the recorded row prints its lines");
            assert!(credited.starts_with("### "), "{name}: {credited}");
            fs::write(&path, "x".repeat(1 << 20)).expect("the long file is written");
            (path, crate::heap::limited(1 << 18, || ended(row)))
        });
        let stop = ended.expect_err("the read's buffer finds no room");
        assert_eq!(
            (stop.code, stop.stdout.as_str()),
            (1, ""),
            "{name}: {stop:?}"
        );
        let lead = format!("{}: ", path.display());
        assert!(stop.stderr.starts_with(&lead), "{name}: {stop:?}");
        assert!(
            stop.stderr.ends_with(" more bytes do not fit in memory"),
            "{name}: {stop:?}"
        );
    }
}

#[test]
fn a_link_loop_at_the_genmc_registry_ends_the_summary_behind_the_lines_it_printed() {
    let name = "genmc: credited for the pr profile";
    let (path, credited, stop) = with_row(include_str!("report_recorded.json"), name, |row| {
        let path = row.dir.join("verification/genmc/expected.json");
        let credited = ended(row).expect("the recorded row prints its lines");
        fs::remove_file(&path).expect("the registry is removed");
        std::os::unix::fs::symlink("expected.json", &path).expect("the link is made");
        let stop = ended(row).expect_err("a link loop is refused");
        (path, credited, stop)
    });
    let printed = credited.split("- genmc ").next().expect("a first piece");
    assert!(printed.starts_with("### GenMC pr profile: credited\n"));
    assert_eq!((stop.code, stop.stdout.as_str()), (1, printed));
    assert_eq!(
        stop.stderr,
        format!(
            "{}: Too many levels of symbolic links (os error 40)",
            path.display()
        ),
        "{stop:?}"
    );
}

#[test]
fn a_report_json_whose_open_fails_at_a_socket_or_a_fifo_ends_the_summary_with_its_line() {
    let scratch = Scratch::new("special-report");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let report = evidence.join("report.json");
    let revision = |_: &[&OsStr]| {
        Ok(Ran {
            code: 0,
            stdout: "0123456789abcdef0123456789abcdef01234567\n".to_owned(),
            stderr: String::new(),
        })
    };
    let host = Host {
        top: &scratch.0,
        env: &|_| None,
        run: &revision,
    };
    let words = ["report", "rc11", "evidence", ""].map(OsString::from);
    ran_at(&evidence, &words[1], REVISION);
    let refused = || Stop::refused(format!("{}: it is no regular file", report.display()));
    let red = "### RC11 litmus oracle: red\n\
               - revision 0123456789abcdef0123456789abcdef01234567\n\
               - reason: the judgment did not run\n";
    socket_at(&report);
    assert_eq!(answer(&words, &host), Err(refused()), "a socket");
    fs::remove_file(&report).expect("the socket is removed");
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        println!("skipped: root opens a file of mode 0");
        return;
    }
    let mode = |mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&report, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    let name = std::ffi::CString::new(report.as_os_str().as_encoded_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    mode(0);
    assert_eq!(answer(&words, &host), Err(refused()), "a FIFO of mode 0");
    fs::remove_file(&report).expect("the FIFO is removed");
    fs::write(&report, r#"{"credited": true}"#).expect("the report is written");
    mode(0);
    assert_eq!(
        answer(&words, &host),
        Ok(red.to_owned()),
        "a file of mode 0"
    );
}

/// `ten_slowest` returns `<numeric name suffix> <seconds>` entries in Kani summary order for a
/// credited report. The report holds `seconds` in order under names that descend from
/// `h<seconds.len() - 1>` to `h00`. With at least two harnesses, descending numeric suffixes
/// distinguish report order from ascending suffix order.
fn ten_slowest(seconds: &[&str]) -> Vec<String> {
    let harnesses: Vec<String> = seconds
        .iter()
        .enumerate()
        .map(|(place, held)| {
            let name = seconds.len() - 1 - place;
            format!(r#""h{name:02}": {{"checks": 1, "covers": 1, "seconds": {held}}}"#)
        })
        .collect();
    let report = format!(
        r#"{{"credited": true, "harnesses": {{{}}}}}"#,
        harnesses.join(", ")
    );
    let scratch = Scratch::new("kani-ranking");
    let evidence = scratch.0.join("evidence");
    std::fs::create_dir(&evidence).expect("the evidence directory is made");
    std::fs::write(evidence.join("report.json"), report).expect("the report is written");
    let revision = |_: &[&OsStr]| {
        Ok(Ran {
            code: 0,
            stdout: "0123456789abcdef0123456789abcdef01234567\n".to_owned(),
            stderr: String::new(),
        })
    };
    let host = Host {
        top: &scratch.0,
        env: &|_| None,
        run: &revision,
    };
    let words = ["report", "kani", "evidence", "pr"].map(OsString::from);
    let printed = answer(&words, &host).expect("the summary prints");
    let listed = printed.lines().filter_map(|line| {
        let (name, counts) = line.strip_prefix("- h")?.split_once(':')?;
        let took = counts.strip_prefix(" 1 checks, 1 covers, ")?;
        Some(format!("{name} {}", took.strip_suffix(" s")?))
    });
    listed.collect()
}

/// The Kani summary ranks numeric `seconds` in descending order, followed by `NaN` harnesses in
/// report order.
#[test]
fn the_kani_ranking_places_nan_seconds_behind_every_number() {
    let one = [
        "98.9", "57.4", "3.0", "26.0", "NaN", "46.5", "36.7", "45.0", "98.7", "98.2", "94.1",
        "52.3", "67.7", "19.0", "18.3", "38.3", "16.0", "59.7", "87.1", "41.7", "7.7",
    ];
    assert_eq!(
        ten_slowest(&one),
        [
            "20 98.9", "12 98.7", "11 98.2", "10 94.1", "02 87.1", "08 67.7", "03 59.7", "19 57.4",
            "09 52.3", "15 46.5",
        ]
    );
    let most = [
        "98.9", "NaN", "NaN", "26.0", "NaN", "46.5", "NaN", "NaN", "98.7", "98.2", "NaN", "NaN",
        "67.7", "NaN", "NaN", "NaN", "NaN", "59.7", "NaN", "NaN", "7.7",
    ];
    assert_eq!(
        ten_slowest(&most),
        [
            "20 98.9", "12 98.7", "11 98.2", "08 67.7", "03 59.7", "15 46.5", "17 26.0", "00 7.7",
            "19 nan", "18 nan",
        ]
    );
}

/// A command the summary starts reads the end of input at once, as under the inline program,
/// whose commands inherited its exhausted here-document: the summary's own standard input, an
/// open pipe here, does not reach the command.
#[test]
fn a_started_command_reads_the_end_of_input() {
    let name = EOF_CASE;
    if let Some(second) = rerun_with_open_input(module_path!(), name) {
        if let Err(report) = second {
            panic!("{report}");
        }
        return;
    }
    let probe = if cfg!(target_os = "linux") {
        "test /proc/$$/fd/0 -ef /dev/null || exit 2; read -r line; echo $?"
    } else {
        "read -r line; echo $?"
    };
    let words = ["/bin/sh", "-c", probe].map(OsStr::new);
    let environ: Environ = std::env::vars_os().collect();
    let ran = command(Path::new("."), &environ, &words).expect("the shell starts");
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (0, "1\n", "")
    );
}

#[test]
fn a_started_command_s_streams_read_a_carriage_return_as_a_line_feed() {
    let script = r"printf 'a\r\nb\rc\n'; printf 'd\r\n' >&2";
    let words = ["/bin/sh", "-c", script].map(OsStr::new);
    let environ: Environ = std::env::vars_os().collect();
    let ran = command(Path::new("."), &environ, &words).expect("the shell starts");
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (0, "a\nb\nc\n", "d\n")
    );
}

/// For a program name without a `/`, `command` searches the supplied `PATH`, and the program
/// reads `HANDED_MARK` from the supplied environment. With this process's own environment,
/// `command` returns a `Stop` with code 1 for the same words.
#[test]
fn a_bare_name_starts_from_the_path_of_the_handed_environment_and_reads_its_variables() {
    let scratch = Scratch::new("handed-environment");
    script(
        &scratch.0.join("handed-probe"),
        "#!/bin/sh\nprintf '%s' \"$HANDED_MARK\"\n",
    );
    assert_eq!(std::env::var_os("HANDED_MARK"), None);
    let environ: Environ = vec![
        ("PATH".into(), scratch.0.clone().into_os_string()),
        ("HANDED_MARK".into(), "handed".into()),
    ];
    let words = [OsStr::new("handed-probe")];
    let ran = command(Path::new("."), &environ, &words).expect("the stand-in starts");
    assert_eq!((ran.code, ran.stdout.as_str()), (0, "handed"));
    let own: Environ = std::env::vars_os().collect();
    let missed = command(Path::new("."), &own, &words).err();
    let missed = missed.expect("this process's PATH holds no such program");
    assert!(
        missed.code == 1 && missed.stderr.starts_with("handed-probe cannot start: "),
        "{missed:?}"
    );
}

#[test]
fn a_command_of_no_word_is_refused() {
    let stop = command(Path::new("."), &Environ::new(), &[]).err();
    assert_eq!(stop, Some(Stop::refused("the command names no program")));
}

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn searched(top: &Path, path: &OsStr) -> Result<String, Stop> {
    fs::create_dir(top.join("evidence")).expect("the evidence directory is made");
    ran_at(&top.join("evidence"), OsStr::new("rc11"), REVISION);
    let environ: Environ = vec![("PATH".into(), path.to_owned())];
    let host = Host {
        top,
        env: &|_| None,
        run: &|words| command(top, &environ, words),
    };
    answer(
        &["report", "rc11", "evidence", ""].map(OsString::from),
        &host,
    )
}

#[test]
fn the_summary_starts_git_from_an_entry_ahead_of_one_of_path_max_bytes() {
    let scratch = Scratch::new("overlong-entry");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the directory is made");
    script(
        &bin.join("git"),
        &format!("#!/bin/sh\nprintf '%s' \"$PATH\" > handed\necho {REVISION}\n"),
    );
    let long = "x".repeat(libc::PATH_MAX as usize);
    let path = [bin.as_os_str(), OsStr::new(&long), OsStr::new("/usr/bin")].join(OsStr::new(":"));
    let printed = searched(&scratch.0, &path);
    let red = format!(
        "### RC11 litmus oracle: red\n- revision {REVISION}\n- reason: the judgment did not run\n"
    );
    assert_eq!(printed, Ok(red));
    let handed = fs::read(scratch.0.join("handed")).expect("the stand-in wrote its PATH");
    assert_eq!(OsString::from_vec(handed), path);
}

#[test]
fn a_candidate_that_loops_ends_the_summary_ahead_of_the_next_entry() {
    let scratch = Scratch::new("looping-candidate");
    for name in ["loop", "bin"] {
        fs::create_dir(scratch.0.join(name)).expect("the directory is made");
    }
    std::os::unix::fs::symlink("git", scratch.0.join("loop/git")).expect("the link is made");
    script(
        &scratch.0.join("bin/git"),
        &format!("#!/bin/sh\necho {REVISION}\n"),
    );
    let path = [scratch.0.join("loop"), scratch.0.join("bin")].map(PathBuf::into_os_string);
    let stop = searched(&scratch.0, &path.join(OsStr::new(":"))).expect_err("the search ends");
    assert!(
        stop.code == 1 && stop.stdout.is_empty() && stop.stderr.starts_with("git cannot start: "),
        "{stop:?}"
    );
}

#[test]
fn a_failed_read_of_a_stream_is_refused_and_the_command_is_reaped() {
    let environ: Environ = std::env::vars_os().collect();
    let mut child = crate::git::spawned(&environ, "/bin/sleep", |command| {
        command
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("sleep starts");
    let directory = fs::File::open(".").expect("the working directory opens");
    child.stdout = Some(ChildStdout::from(OwnedFd::from(directory)));
    let id = libc::pid_t::try_from(child.id()).expect("a process ID fits");
    let stop = captured(&"sleep", child).err().expect("the read fails");
    assert!(
        stop.code == 1
            && stop.named
            && stop
                .stderr
                .starts_with("sleep's output cannot be collected: "),
        "{stop:?}"
    );
    // SAFETY: signal 0 delivers nothing and only asks whether `id` names a process.
    let asked = unsafe { libc::kill(id, 0) };
    let gone = std::io::Error::last_os_error().raw_os_error();
    assert_eq!((asked, gone), (-1, Some(libc::ESRCH)));
}

const DISCARDED: &str = "KESTRIKE_TOOLS_DISCARDED_EXIT";

#[test]
fn a_command_s_streams_are_read_beside_its_exit() {
    let ignored = crate::process::refuse_ignored_sigchld().is_err();
    assert_eq!(ignored, std::env::var_os(DISCARDED).is_some());
    let words = ["/bin/sh", "-c", "echo out; echo err >&2; exit 3"].map(OsStr::new);
    let environ: Environ = std::env::vars_os().collect();
    let ran = command(Path::new("."), &environ, &words).expect("the shell starts");
    let code = if ignored { 0 } else { 3 };
    assert_eq!(
        (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
        (code, "out\n", "err\n")
    );
}

#[test]
fn a_command_s_discarded_exit_reads_as_0_under_an_ignored_sigchld() {
    let name = "a_command_s_streams_are_read_beside_its_exit";
    let named = format!("{DISCARDED}=1");
    crate::restart::passes_under(module_path!(), name, &["--ignore-signal=CHLD", &named]);
}

const EOF_CASE: &str = "a_started_command_reads_the_end_of_input";

#[test]
fn an_inherited_marker_that_names_no_token_still_starts_the_second_run() {
    crate::restart::runs_its_own_rows(module_path!(), EOF_CASE, OPEN_INPUT, &[], 1);
}

/// Clearing the default ACL lets the rerun's umask govern token creation under `TMPDIR`.
#[cfg(target_os = "linux")]
#[test]
fn the_open_input_rerun_passes_under_a_umask_that_clears_the_owner_s_read_bit() {
    use std::os::unix::fs::PermissionsExt;

    let scratch = Scratch::new("masked-rerun");
    crate::paths::tests::clear_default_list(&scratch.0);
    let control = scratch.0.join("control");
    let mut masked = std::process::Command::new("/bin/sh");
    masked
        .args([
            "-c",
            "umask 0400 && : > \"$1\" && shift && exec \"$@\"",
            "sh",
        ])
        .arg(&control)
        .arg(std::env::current_exe().expect("the test executable's path"))
        .args(["--exact", "--test-threads=1"])
        .arg(crate::restart::case_id(module_path!(), EOF_CASE))
        .env("TMPDIR", &scratch.0);
    let output = crate::restart::bounded(masked, std::time::Duration::from_secs(300));
    let mode = fs::symlink_metadata(&control)
        .expect("the shell made the control")
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o266, "the control's mode is {mode:o}");
    let passed = String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed");
    assert!(
        output.status.success() && passed,
        "the case ended with {} under umask 0400",
        output.status
    );
}

/// If `name` matches zero tests, the second run exits 0, but `rerun_with_open_input` returns
/// `Some(Err(report))`.
#[test]
fn a_second_run_that_starts_no_test_is_a_fault() {
    let second = rerun_with_open_input(module_path!(), "a_test_of_another_name");
    let report = second
        .expect("this run is the first")
        .expect_err("a run of zero tests is a fault");
    assert!(
        report.contains("passed another count of tests than one") && report.contains("0 passed"),
        "{report}"
    );
}

#[test]
fn a_second_run_that_leaves_its_start_unclaimed_is_a_fault() {
    let second = rerun_with_open_input(module_path!(), "a_command_of_no_word_is_refused");
    let report = second
        .expect("this run is the first")
        .expect_err("an unclaimed start is a fault");
    assert!(
        report.contains("left its start unclaimed") && report.contains("1 passed"),
        "{report}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_second_run_is_reported_in_blocks_that_hold_no_summary_line() {
    use std::io::Write as _;

    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;
    use crate::test_run::summaries;
    use crate::text::Text;

    const NAME: &str = "a_failed_second_run_is_reported_in_blocks_that_hold_no_summary_line";
    const PRINTED: &str = "a line of the second run";
    const PAYLOAD: &str = "the second run fails";
    const ERROR: &str = "the second run's own standard error";
    const DECOY: &str = "test result: FAILED. 9 passed; 9 failed; a line of standard error";
    let Some(second) = rerun_with_open_input(module_path!(), NAME) else {
        println!("{PRINTED}");
        std::io::stderr()
            .write_all(format!("{DECOY}\n{ERROR}").as_bytes())
            .expect("the second run writes its standard error");
        panic!("{PAYLOAD}");
    };
    let report = second.expect_err("the second run fails");
    let id = crate::restart::case_id(module_path!(), NAME);
    let [out, err] = crate::red_green::expected::QUOTED;
    let (head, blocks) = report.split_once('\n').expect("a first line");
    assert_eq!(
        head,
        format!("the second run of {id} ended with exit status: 101")
    );
    let (stdout, stderr) = blocks
        .strip_prefix(&format!("{out}{id}\n"))
        .and_then(|rest| rest.split_once(&format!("{err}{id}\n")))
        .unwrap_or_else(|| panic!("a block of each stream under the run's ID:\n{report}"));
    assert!(stdout.contains(&format!("\n| {PRINTED}\n")), "{report}");
    assert!(
        stdout.contains("\n| test result: FAILED. 0 passed; 1 failed;"),
        "{report}"
    );
    assert_eq!(stderr, format!("| {DECOY}\n| {ERROR}\n\n"), "{report}");
    assert_eq!(
        summaries(&Text::from(report.as_str())),
        Vec::<Text>::new(),
        "{report}"
    );
    let kept = unframed(report.as_bytes(), &Text::from("a::parent_case"), STREAMS[0]);
    for held in [PRINTED, PAYLOAD, ERROR] {
        assert!(kept.contains(&Text::from(held)), "{held:?} in {kept:?}");
    }
    for framing in [
        "test result: FAILED. 0 passed",
        "running 1 test",
        "failures:",
    ] {
        assert!(
            !kept.contains(&Text::from(framing)),
            "{framing:?} in {kept:?}"
        );
    }
}

/// With `RUST_TEST_NOCAPTURE=1`, libtest prints a failed case's lines outside the
/// `---- <test> stdout ----` block in the second run's report.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_second_run_is_reported_in_its_blocks_under_an_inherited_nocapture() {
    crate::restart::passes_under(
        module_path!(),
        "a_failed_second_run_is_reported_in_blocks_that_hold_no_summary_line",
        &["RUST_TEST_NOCAPTURE=1"],
    );
}

const CREDITABLE: &str = r#"{"credited": true, "cases": {}, "verdict": "credited", "baseline": "b", "seeds": 1, "runs": 5, "campaign": {"seeds": 1}, "parsers": {"record": {}, "wire": {}}}"#;

fn summary_records() -> Vec<(String, String)> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/rust-lane.sh");
    let script =
        fs::read_to_string(&script).unwrap_or_else(|error| panic!("{}: {error}", script.display()));
    let (_, behind) = script
        .split_once("\nSUMMARY_RECORD=(\n")
        .expect("the lane script opens the list SUMMARY_RECORD");
    let (rows, _) = behind
        .split_once("\n)\n")
        .expect("the lane script closes the list SUMMARY_RECORD");
    rows.lines()
        .map(|row| {
            let (lane, file) = row
                .strip_prefix("  ")
                .and_then(|row| row.split_once(':'))
                .unwrap_or_else(|| panic!("the row {row:?} is no lane, colon and file"));
            (lane.to_owned(), file.to_owned())
        })
        .collect()
}

/// `summarized` returns the summary of `lane`, printed in a checkout at `REVISION`, over an evidence
/// directory that holds [`CREDITABLE`] at `held` and, for each lane and commit of `ran`, the commit of a
/// run where that lane records it. The host supplies stand-ins for `git`, the inventory, and `cargo`.
fn summarized(lane: &str, held: &str, ran: &[(&str, &str)]) -> Result<String, Stop> {
    let runs: Vec<(&str, String)> = ran
        .iter()
        .map(|(lane, commit)| run_of(OsStr::new(lane), commit))
        .collect();
    let runs = runs.iter().map(|(name, text)| (*name, text.as_str()));
    let files: Vec<(&str, &str)> = std::iter::once((held, CREDITABLE)).chain(runs).collect();
    summarized_over(lane, &files)
}

/// `summarized_over` is [`summarized`] over an evidence directory of `files`, each a name and its text.
fn summarized_over(lane: &str, files: &[(&str, &str)]) -> Result<String, Stop> {
    let scratch = Scratch::new("summary-record");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    for (name, text) in files {
        fs::write(evidence.join(name), text).expect("the record is written");
    }
    let started = |words: &[&OsStr]| {
        let stdout = if words[0] == "bash" {
            r#"{"qualified": {"fuzz": {"rows": []}, "fuzz-smoke": {"rows": []}}}"#.to_owned()
        } else {
            format!("{REVISION}\n")
        };
        Ok(Ran {
            code: 0,
            stdout,
            stderr: String::new(),
        })
    };
    let host = Host {
        top: &scratch.0,
        env: &|name| (name == "STABLE").then(|| OsString::from("stable")),
        run: &started,
    };
    let words = ["report", lane, "evidence", "pr"].map(OsString::from);
    answer(&words, &host)
}

/// `heading` returns the first line of [`summarized`] for the runs `ran`.
fn heading(lane: &str, held: &str, ran: &[(&str, &str)]) -> String {
    let printed = match summarized(lane, held, ran) {
        Ok(printed) => printed,
        Err(stop) => stop.stdout,
    };
    printed.lines().next().unwrap_or_default().to_owned()
}

/// A saved report is credited under the name of the lane that it is of, and under no other: both
/// searches, both architecture lanes and every other lane that the selection judges keep it in
/// `report.json`. Under its own lane's name a recorded row's whole evidence prints every line that the
/// row holds behind the heading and ends with 0. The nightly search and the x86-64 lane, which no row
/// was recorded for, take the evidence and the declaration of the other search and of the other
/// architecture.
#[test]
fn a_saved_report_is_credited_under_the_name_of_its_own_lane_alone() {
    const SEARCH: (&str, &str) = (
        "search",
        "search: a search lane prints its witness and bound lines",
    );
    const ISA: (&str, &str) = ("isa-aarch64", "isa-aarch64: the architecture lane's lines");
    let plain = |name: &'static str| ("", name);
    let workspace = plain("workspace: credited with witnesses and pins");
    let asan = plain("asan: credited with its envelope");
    let qemu = plain("qemu: credited with its guest and envelope");
    let miri = plain("miri: credited with controls and pins");
    let loom = plain("loom: a module in a file of its name");
    let campaigns = plain("campaigns: a lane with no pattern prints no run line");
    let long_run = plain("long-run: the long-run lane's lines");
    let lanes = [
        ("workspace", "ordinary", "", workspace),
        ("asan", "asan", "", asan),
        ("qemu", "qemu", "", qemu),
        ("miri", "miri", "", miri),
        ("sweep", "miri-sweep", "", plain("sweep: credited")),
        ("loom", "loom", "word_model", loom),
        ("search", "qualified", "search", SEARCH),
        ("search-nightly", "qualified", "search-nightly", SEARCH),
        ("campaigns", "qualified", "campaigns", campaigns),
        ("long-run", "qualified", "long-run", long_run),
        ("isa-x86-64", "qualified", "isa-x86-64", ISA),
        ("isa-aarch64", "qualified", "isa-aarch64", ISA),
    ];
    let recorded = recorded_summaries();
    let named = |cfg: &str, module: &str| format!("{cfg} {module}").trim_end().to_owned();
    for (of, cfg, module, (declared, name)) in lanes {
        with_row(&recorded, name, |row| {
            let rewritten = |file: &str, from: &str, to: &str| {
                let path = row.dir.join(file);
                let text = fs::read_to_string(&path).expect("the row's file reads");
                assert!(text.contains(from), "{name}: {file} holds no {from}");
                fs::write(&path, text.replacen(from, to, 1)).expect("the row's file is written");
            };
            let stated = match module {
                "" => "null".to_owned(),
                module => format!(r#""{module}""#),
            };
            let selection = format!(r#"{{"cfg": "{cfg}", "module": {stated}, "#);
            rewritten("evidence/report.json", "{", &selection);
            if !declared.is_empty() {
                let key = |lane: &str| format!(r#""{lane}": {{"crate""#);
                rewritten("inventory.json", &key(declared), &key(of));
            }
            for (asked, asked_cfg, asked_module, _) in lanes {
                let loom = if asked == "loom" { asked_module } else { "" };
                let words = ["report", asked, "evidence", loom].map(OsString::from);
                let ended = ended_on(row, &words);
                if of == asked {
                    let printed = ended.unwrap_or_else(|stop| panic!("{of}: {stop:?}"));
                    let (heading, lines) = printed.split_once('\n').expect("a heading");
                    assert!(heading.ends_with(": selection credited"), "{of}: {heading}");
                    let recorded = row.text("stdout").expect("the row's output");
                    let (_, recorded) = recorded.split_once('\n').expect("a recorded heading");
                    assert!(recorded.lines().count() > 2, "{name}: {recorded}");
                    assert_eq!(lines, recorded, "{of}");
                    continue;
                }
                let stop = ended.expect_err("another lane's report");
                let reason = format!(
                    ": red\n- revision {REVISION}\n- reason: the report is of the selection {}, and the \
                     summary of {} was asked for\n",
                    named(cfg, module),
                    named(asked_cfg, asked_module)
                );
                let printed = stop.stdout;
                assert!(printed.ends_with(&reason), "{of} as {asked}: {printed}");
                assert_eq!(printed.lines().count(), 3, "{of} as {asked}: {printed}");
                assert_eq!(stop.code, 1, "{of} as {asked}");
            }
        });
    }
}

/// A name that the evidence states adds no line to the summary: a report's selection prints with its
/// escapes, and a receipt whose revision is another value than a whole object name is refused ahead of
/// every line. A receipt of `null` there records no commit, as one without the member.
#[test]
fn a_stored_name_of_several_lines_prints_no_line_of_its_own() {
    let report = CREDITABLE.replacen(
        '{',
        r####"{"cfg": "asan\n### Workspace suite: selection credited", "module": "a\tb", "####,
        1,
    );
    let ran = format!("{REVISION}\n");
    let files = [("report.json", &*report), ("commit.txt", &*ran)];
    let stop = summarized_over("workspace", &files).expect_err("another selection's report");
    let red = format!(
        "### Workspace suite: red\n- revision {REVISION}\n- reason: the report is of the selection \
         asan\\n### Workspace suite: selection credited a\\tb, and the summary of ordinary was asked for\n"
    );
    assert_eq!((stop.code, stop.stdout), (1, red));
    let received = |stated: &str| {
        let receipt = format!(r#"{{"revision": {stated}}}"#);
        summarized_over(
            "quint",
            &[("report.json", CREDITABLE), ("receipt.json", &receipt)],
        )
    };
    for stated in [
        r#""0123\n### Quint models: credited""#,
        &format!(r#""{}""#, &REVISION[1..]),
        &format!(r#""{}""#, REVISION.to_uppercase()),
        r#""HEAD""#,
        r#""""#,
        "false",
        "0",
        "[]",
    ] {
        assert_eq!(
            received(stated),
            Err(Stop::refused(
                "receipt.json: its revision is no whole object name"
            )),
            "{stated}"
        );
    }
    let unrecorded = received("null").expect("a receipt of no commit");
    assert_eq!(
        Ok(&unrecorded),
        summarized("quint", "report.json", &[]).as_ref()
    );
    assert!(
        unrecorded.starts_with("### Quint models: credited\n"),
        "{unrecorded}"
    );
}

/// Where Git names no commit the summary calls nothing one. Git prints `HEAD` and fails in a repository
/// that holds no commit.
#[test]
fn a_checkout_without_a_commit_is_said_to_have_none_that_is_known() {
    let name = "rc11: no git output";
    with_row(include_str!("report_recorded.json"), name, |row| {
        script(&row.dir.join("bin/git"), "#!/bin/sh\necho HEAD\nexit 128\n");
        let printed = ended(row).expect("the summary prints");
        assert_eq!(
            printed.lines().nth(1),
            Some(
                "- revision unknown: the run recorded no commit, and this checkout's commit is not known"
            ),
            "{printed}"
        );
        ran_at(&row.dir.join("evidence"), OsStr::new("rc11"), REVISION);
        let stop = ended(row).expect_err("a run of a commit that is not the checkout's");
        let red = format!(
            "### rc11: red\n- revision {REVISION}\n- reason: the run recorded that commit, and this checkout's \
             commit is not known; print the summary from a checkout of the run's commit\n"
        );
        assert_eq!((stop.code, stop.stdout), (1, red));
    });
}

/// The evidence that reads as credited in a checkout at the run's own commit gives no word of its
/// result in a checkout at another. A run that recorded no commit has its lines, and the commit that
/// they name is marked as the checkout's. A lane takes its commit from its own record alone: `quint`
/// from the receipt and every other lane from `commit.txt`, whatever the other file states.
#[test]
fn a_run_of_another_commit_is_summarized_by_both_commits_and_no_word_of_its_result() {
    const OTHER: &str = "89abcdef0123456789abcdef0123456789abcdef";
    for (lane, file) in summary_records() {
        let red = format!(
            "### {lane}: red\n- revision {OTHER}\n- reason: the run recorded that commit, and this checkout \
             stands at {REVISION}; print the summary from a checkout of the run's commit\n"
        );
        let left = if lane == "quint" {
            "workspace"
        } else {
            "quint"
        };
        for ran in [&[(&*lane, OTHER)][..], &[(&*lane, OTHER), (left, REVISION)]] {
            let elsewhere = summarized(&lane, &file, ran).expect_err("another checkout");
            assert_eq!((elsewhere.code, &elsewhere.stdout), (1, &red), "{ran:?}");
        }
        let own = [(&*lane, REVISION), (left, OTHER)];
        assert_eq!(
            heading(&lane, &file, &own),
            heading(&lane, &file, &own[..1])
        );
        let unrecorded = match summarized(&lane, &file, &[]) {
            Ok(printed) => printed,
            Err(stop) => stop.stdout,
        };
        let marked =
            format!("- revision {REVISION} is this checkout's commit: the run recorded none");
        let second = unrecorded.lines().nth(1).unwrap_or_default();
        assert!(second.starts_with(&marked), "{lane}: {unrecorded}");
    }
}

/// A credited heading ends with `credited` for a checker lane or a lane the selection judges, and
/// `passed` for a fuzz lane.
#[test]
fn each_lane_of_the_script_s_record_list_is_credited_from_its_listed_file_and_from_no_other() {
    let rows = summary_records();
    let mut files: Vec<&str> = rows.iter().map(|(_, file)| file.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    assert!(files.len() > 1, "{files:?}");
    let mut read = Vec::new();
    let mut listed = Vec::new();
    for (lane, file) in &rows {
        for held in &files {
            let heading = heading(lane, held, &[(lane, REVISION)]);
            let credited = heading.ends_with(": credited")
                || heading.ends_with(": selection credited")
                || heading.ends_with(": passed");
            assert!(
                credited || heading.ends_with(": red"),
                "{lane} over {held}: {heading}"
            );
            read.push((lane.as_str(), *held, credited));
            listed.push((lane.as_str(), *held, held == file));
        }
        let heading = heading(lane, file, &[(lane, REVISION)]);
        let named = lane == "workspace" || !heading.contains("Workspace suite");
        assert!(named, "the summary holds no title for the lane {lane}");
    }
    assert_eq!(read, listed);
}
