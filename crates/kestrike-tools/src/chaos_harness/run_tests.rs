use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::*;
use crate::chaos_harness::tests::alone;
use crate::chaos_judges::core::evidence_support::object;
use crate::chaos_judges::core::row_digest;
use crate::chaos_judges::core::values::member;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;

const JUDGES: [Judge<'static>; 2] = [
    Judge {
        tool: "chaos-judge-validity",
        digest: "the validity digest",
    },
    Judge {
        tool: "chaos-judge-invariant",
        digest: "the invariant digest",
    },
];

const SCENARIO: &str = r#"{"id": "ks-upload", "judge": "chaos-judge-validity ks-upload",
  "load": {"reference": "upload; no figure", "workers": 2, "batch_s": 3, "for_s": 4, "count_restarts": 1},
  "deadline_s": 600, "invariants": ["ks-one"]}"#;
const INVARIANT: &str = r#"{"id": "ks-one", "judge": "chaos-judge-invariant ks-one",
  "control": {"expect": "the rule text"}}"#;

const CAMPAIGN: &str = r#"#!/bin/sh
name=$1; [ "$name" = sim ] && name=listing
echo "$*" >> "$HOME/args.$name"
echo "${SECRET-unset}|${CAMPAIGN_CGROUP_ROOT-unset}" > "$HOME/environ.$name"
[ -f "$HOME/act.$name" ] && . "$HOME/act.$name"
[ -f "$HOME/out.$name" ] && /usr/bin/cat "$HOME/out.$name"
exit "$(/usr/bin/cat "$HOME/exit.$name" 2>/dev/null || echo 0)"
"#;

const JUDGE: &str = r#"#!/bin/sh
started=$(/usr/bin/sed -n 's/^  "started": "\(.*\)",$/\1/p' "$5/run.json")
evidence=$(cd "$5" && for f in *; do
  /usr/bin/printf '"%s": "%s", ' "$f" "$(/usr/bin/sha256sum "$f" | /usr/bin/cut -d' ' -f1)"; done)
[ -f "$STAND/receipt.$3" ] && /usr/bin/sed -e "s|@STARTED@|$started|g" \
  -e "s|@EVIDENCE@|{${evidence%, }}|" "$STAND/receipt.$3" > "$7"
echo "$3 was judged by $2 under $1"
echo "$PWD|$5|$7" > "$STAND/places.$3"
exit "$(/usr/bin/cat "$STAND/exit.$3" 2>/dev/null || echo 0)"
"#;

struct Bench {
    scratch: Scratch,
    program: Vec<OsString>,
    top: PathBuf,
    /// The directory `CAMPAIGN_CGROUP_ROOT` names in the harness's variables.
    variable: &'static str,
}

/// `Seen` keeps what it is given and, at its first write that holds a byte, the run record and the
/// names of the kept receipts as they then stand.
struct Seen {
    top: PathBuf,
    first: Option<(String, Vec<String>)>,
    bytes: Vec<u8>,
}

impl Seen {
    fn standing(top: &Path) -> (String, Vec<String>) {
        let record = fs::read_to_string(top.join("chaos/runs/run-1/run.json")).unwrap_or_default();
        let receipts = fs::read_dir(top.join("chaos/receipts/run-1"));
        let named = |entry: io::Result<fs::DirEntry>| entry.ok()?.file_name().into_string().ok();
        let mut names: Vec<String> = receipts.into_iter().flatten().filter_map(named).collect();
        names.sort();
        (record, names)
    }
}

impl Write for Seen {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.first.is_none() && !bytes.is_empty() {
            self.first = Some(Self::standing(&self.top));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `tree` opens the scratch directory `named` as a delegated cgroup root, which a case makes with a
/// `cgroup.procs` of its own.
fn tree(named: &OsStr) -> Result<Root, Text> {
    let handle = File::open(named).map_err(|error| Text::from(error.to_string()))?;
    Root::admitted(handle, PathBuf::from(named))
}

impl Bench {
    fn new() -> Self {
        let scratch = Scratch::new("chaos-harness-run");
        let at = |name: &str| scratch.0.join(name);
        for directory in ["top", "top/chaos", "stand", "archive", "roots", "cgroup"] {
            fs::create_dir(at(directory)).expect("the directory is new");
        }
        let ledger = format!(r#"{{"invariants": [{INVARIANT}], "scenarios": [{SCENARIO}]}}"#);
        fs::write(at("top/chaos/ledger.json"), ledger).expect("the ledger");
        fs::write(at("archive/build"), b"the build\n").expect("the build record");
        fs::write(at("cgroup/cgroup.procs"), b"").expect("the root's procs");
        script(&at("campaign"), CAMPAIGN);
        script(&at("judge"), JUDGE);
        let program = vec![at("judge").into_os_string(), OsString::from("the-top")];
        let top = at("top");
        let bench = Self {
            scratch,
            program,
            top,
            variable: "cgroup",
        };
        bench.set(
            "out.listing",
            r#"{"capabilities": "profile: upload class=live\n"}"#,
        );
        bench.set(
            "out.sweep-status",
            r#"{"elapsed_s": 4.5, "profiles": {"upload": {"next": 9}}}"#,
        );
        bench.set("out.confirm", r#"{"dispatch": "queue_empty"}"#);
        bench.set("out.findings", r#"{"findings": []}"#);
        bench.set("act.sweep", r#"/usr/bin/mkdir "$3""#);
        for (row, outcome) in [("ks-upload", "held"), ("ks-one", "held")] {
            bench.receipt(row, outcome, "live", "");
        }
        bench
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn set(&self, name: &str, text: &str) {
        fs::write(self.at("stand").join(name), text).expect("the stand-in's control file");
    }

    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.at(name)).unwrap_or_else(|_| String::from("<absent>"))
    }

    /// `receipt` sets the receipt the stand-in judge of `row` writes: the judgement's binding with
    /// `outcome`, in which the judge fills the evidence map and the run's start.
    fn receipt(&self, row: &str, outcome: &str, mode: &str, defect: &str) {
        let tool = if row == "ks-upload" {
            JUDGES[0]
        } else {
            JUDGES[1]
        };
        let scenario = format!(r#""ks-upload": "{}""#, row_digest(&object(SCENARIO)));
        let own = format!(r#""ks-one": "{}", "#, row_digest(&object(INVARIANT)));
        let own = if row == "ks-upload" { "" } else { &own };
        let build = sha256(&self.at("archive/build")).expect("the build's digest");
        let text = format!(
            r#"{{"key": {{"row": "{row}", "scenario": "ks-upload", "mode": "{mode}", "defect": "{defect}",
 "command": ["{name}", "{row}"], "evidence": @EVIDENCE@, "system_build": "{build}",
 "harness": {{"chaos-run-scenario": "the harness digest"}}, "judge": {{"{name}": "{digest}"}},
 "rows": {{{own}{scenario}}}, "outcome": "{outcome}", "detail": "a run broke the rule text"}},
 "run": {{"run_id": "run-1", "started": "@STARTED@", "judged": "@STARTED@"}}}}"#,
            name = tool.tool,
            digest = tool.digest,
        );
        self.set(&format!("receipt.{row}"), &text);
    }

    fn harness(&self, args: &[&str]) -> (u8, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = self.harness_into(args, &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).expect("the harness writes UTF-8");
        (code, text(out), text(err))
    }

    fn harness_into(&self, args: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
        let top = self.top.clone();
        let start = Start {
            top: &top,
            tool: "chaos-run-scenario",
            digest: "the harness digest",
            judges: &JUDGES,
            program: &self.program,
        };
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let variable =
            |name: &str, path: &str| (OsString::from(name), self.at(path).into_os_string());
        let environ = vec![
            variable("HOME", "stand"),
            variable("STAND", "stand"),
            variable("CAMPAIGN_CGROUP_ROOT", self.variable),
            (
                OsString::from("SECRET"),
                OsString::from("kept from campaign"),
            ),
        ];
        run_under(
            &start,
            &args,
            &environ,
            tree,
            crate::chaos_harness::tests::built,
            out,
            err,
        )
    }

    fn paths(&self) -> [String; 3] {
        ["archive", "campaign", "roots"]
            .map(|name| self.at(name).to_str().expect("a UTF-8 path").to_owned())
    }

    fn run(&self, more: &[&str]) -> (u8, String, String) {
        let [archive, campaign, roots] = self.paths();
        let mut args = vec!["ks-upload", "run-1", "--archive", &archive];
        args.extend(["--campaign", &campaign, "--roots", &roots]);
        args.extend(more);
        self.harness(&args)
    }

    fn record(&self) -> Object {
        object(&self.file("top/chaos/runs/run-1/run.json"))
    }
}

fn refusal(bench: &Bench, args: &[&str]) -> String {
    let (code, out, err) = bench.harness(args);
    assert_eq!((code, out.as_str()), (2, ""), "{args:?}: {err}");
    err
}

#[test]
fn a_dry_run_checks_the_ledger_the_scenario_and_the_run_id_and_makes_nothing() {
    let bench = Bench::new();
    let (code, out, err) = bench.harness(&["ks-upload", "run-1", "--dry-run"]);
    let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
    assert_eq!((code, out.as_str(), err.as_str()), (0, line, ""));
    let (code, out, _) = bench.harness(&["--dry-run", "--control", "k9", "ks-upload", "run-1"]);
    assert_eq!((code, out.as_str()), (0, line));
    assert!(!bench.at("top/chaos/runs").exists() && !bench.at("top/chaos/receipts").exists());
}

#[test]
fn a_start_is_refused_with_exit_2_for_each_argument_run_id_and_ledger_it_cannot_take() {
    let mut bare = Bench::new();
    for program in [Vec::new(), vec![OsString::from("judge")]] {
        bare.program = program;
        let (code, out, err) = bare.harness(&["ks-upload", "run-1", "--dry-run"]);
        let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
        assert_eq!(
            (code, out.as_str(), err.as_str()),
            (0, line, ""),
            "the script refuses no dry run for the judges' program"
        );
    }
    let bench = Bench::new();
    let (code, out, err) = bench.harness(&["--help"]);
    let help = "usage: chaos-run-scenario [-h] [--control DEFECT] [--archive ARCHIVE]\n\
                \x20                         [--campaign CAMPAIGN] [--roots ROOTS]\n\
                \x20                         [--cgroup-root CGROUP_ROOT] [--dry-run]\n\
                \x20                         scenario run-id\n\
                \n\
                Run one chaos scenario as one campaign sweep and judge it.\n\
                \n\
                positional arguments:\n\
                \x20 scenario\n\
                \x20 run-id\n\
                \n\
                optional arguments:\n\
                \x20 -h, --help            show this help message and exit\n\
                \x20 --control DEFECT      run as a control of this defect\n\
                \x20 --archive ARCHIVE     the simulation archive that campaign sim archive wrote\n\
                \x20 --campaign CAMPAIGN   the campaign binary\n\
                \x20 --roots ROOTS         the directory the new sweep root <roots>/<run-id> and\n\
                \x20                       the harness's directory <roots>/<run-id>.harness are\n\
                \x20                       made in; neither may exist\n\
                \x20 --cgroup-root CGROUP_ROOT\n\
                \x20                       the delegated cgroup root; default:\n\
                \x20                       $CAMPAIGN_CGROUP_ROOT\n\
                \x20 --dry-run             check the ledger, the scenario and the run id, then\n\
                \x20                       stop\n";
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (2, help, ""),
        "the script's argument reader prints this help for a tool of this name"
    );
    let (code, out, err) = bench.harness(&[]);
    let usage = help.split("\n\n").next().expect("the usage block");
    let rule = "chaos-run-scenario: error: the following arguments are required: scenario, run-id";
    assert_eq!(
        (code, out.as_str(), err),
        (2, "", format!("{usage}\n{rule}\n"))
    );
    let (code, out, _) = bench.harness(&["ks-upload", "--dry-run", "--", "run-1"]);
    let line = "ks-upload: would sweep upload into chaos/runs/run-1\n";
    assert_eq!(
        (code, out.as_str()),
        (0, line),
        "the run id stands behind the end of the options"
    );
    let dry = |args: &[&str]| refusal(&bench, &[args, &["--dry-run"]].concat());
    assert_eq!(
        dry(&["ks-other", "run-1"]),
        "run_scenario: no scenario 'ks-other' in chaos/ledger.json\n"
    );
    assert_eq!(
        dry(&["ks-upload", "Run_1"]),
        "run_scenario: run id 'Run_1' is no id: lowercase letters and digits joined by single hyphens\n"
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "--control", "K9"]),
        "run_scenario: defect 'K9' is no profile name or label: lowercase letters and digits joined by \
         single hyphens\n"
    );
    let usage = format!("{usage}\n");
    let error = |words: &str| format!("{usage}chaos-run-scenario: error: {words}\n");
    assert_eq!(
        dry(&[]),
        error("the following arguments are required: scenario, run-id")
    );
    assert_eq!(
        dry(&["ks-upload"]),
        error("the following arguments are required: run-id")
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "more"]),
        error("unrecognized arguments: more")
    );
    assert_eq!(
        dry(&["ks-upload", "run-1", "--dry"]),
        error("unrecognized arguments: --dry")
    );
    assert_eq!(
        dry(&["ks-upload", "--bogus", "run-1"]),
        error("unrecognized arguments: --bogus"),
        "an unknown option ahead of the run id is no run id"
    );
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1"]),
        "run_scenario: a run needs --archive, --campaign and --roots\n"
    );
    fs::write(bench.at("top/chaos/ledger.json"), b"{").expect("the ledger");
    assert!(
        dry(&["ks-upload", "run-1"]).starts_with("run_scenario: cannot read chaos/ledger.json: ")
    );
}

/// The harness reports a missing run id with Python 3.9.25's `TypeError` words for a pattern
/// matched on `None`, once the ledger holds the scenario.
#[test]
fn two_separators_leave_no_run_id_and_the_harness_fails_with_the_scripts_type_error() {
    let bench = Bench::new();
    assert_eq!(
        refusal(&bench, &["ks-upload", "--", "--"]),
        "run_scenario: the harness failed: TypeError: expected string or bytes-like object\n"
    );
    assert_eq!(
        refusal(&bench, &["ks-other", "--", "--"]),
        "run_scenario: no scenario 'ks-other' in chaos/ledger.json\n"
    );
    let rule = "is no id: lowercase letters and digits joined by single hyphens";
    let given: [&[&str]; 2] = [
        &["ks-upload", "--dry-run", "--", "--"],
        &["ks-upload", "--control", "K9", "--", "--"],
    ];
    for args in given {
        assert_eq!(
            refusal(&bench, args),
            format!("run_scenario: run id '--' {rule}\n"),
            "{args:?}"
        );
    }
    assert!(!bench.at("top/chaos/runs").exists() && !bench.at("top/chaos/receipts").exists());
}

#[test]
fn a_run_id_whose_directory_or_staging_directory_stands_names_an_earlier_run() {
    for (taken, shown) in [
        ("runs/run-1", "chaos/runs/run-1"),
        ("receipts/run-1", "chaos/receipts/run-1"),
        ("receipts/.run-1.staging", "chaos/receipts/.run-1.staging"),
    ] {
        let bench = Bench::new();
        fs::create_dir_all(bench.at("top/chaos").join(taken)).expect("the earlier run's directory");
        let rule = format!("run_scenario: run id run-1 names an earlier run: {shown} exists\n");
        assert_eq!(refusal(&bench, &["ks-upload", "run-1", "--dry-run"]), rule);
        assert_eq!(bench.run(&[]).2, rule, "a full run refuses the id too");
    }
    let bench = Bench::new();
    fs::create_dir(bench.at("top/chaos/runs")).expect("the runs directory");
    symlink("absent", bench.at("top/chaos/runs/run-1")).expect("a dangling link");
    let refused = refusal(&bench, &["ks-upload", "run-1", "--dry-run"]);
    assert!(
        refused.ends_with("names an earlier run: chaos/runs/run-1 exists\n"),
        "{refused}"
    );
    let bench = Bench::new();
    fs::create_dir(bench.at("elsewhere")).expect("a directory outside the tree");
    symlink(bench.at("elsewhere"), bench.at("top/chaos/runs")).expect("the link");
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1", "--dry-run"]),
        "run_scenario: chaos/runs is a symbolic link: evidence and receipts are written inside the \
         repository\n"
    );
    let bench = Bench::new();
    fs::create_dir(bench.at("elsewhere")).expect("a directory outside the tree");
    symlink(bench.at("elsewhere"), bench.at("top/chaos/receipts")).expect("the link");
    assert_eq!(
        refusal(&bench, &["ks-upload", "run-1", "--dry-run"]),
        "run_scenario: chaos/receipts is a symbolic link: evidence and receipts are written inside the \
         repository\n"
    );
}

#[test]
fn a_run_is_refused_ahead_of_any_directory_for_each_path_it_cannot_take() {
    let bench = Bench::new();
    let refused = |more: &[&str]| {
        let (code, out, err) = bench.run(more);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        assert!(
            !bench.at("top/chaos/runs").exists(),
            "a refused run made a directory"
        );
        err
    };
    let empty = bench.at("stand");
    let empty = empty.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--archive", empty]),
        format!(
            "run_scenario: {empty} holds no build record: --archive names what campaign sim archive wrote\n"
        )
    );
    let build = bench.at("archive/build");
    let build = build.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--campaign", build]),
        format!("run_scenario: {build} is no executable file\n")
    );
    assert_eq!(
        refused(&["--roots", build]),
        "run_scenario: --roots names a directory\n"
    );
    let folder = bench.at("archive");
    let folder = folder.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(&["--campaign", folder]),
        format!("run_scenario: {folder} is no executable file\n"),
        "a directory the caller may search is no executable file"
    );
    let away = Scratch::new("chaos-harness-away");
    fs::create_dir(away.0.join("archive")).expect("the directory is new");
    fs::write(away.0.join("archive/build"), b"the build\n").expect("the build record");
    script(&away.0.join("campaign"), CAMPAIGN);
    for (option, name) in [("--archive", "archive"), ("--campaign", "campaign")] {
        let path = away.0.join(name);
        assert_eq!(
            refused(&[option, path.to_str().expect("a UTF-8 path")]),
            "run_scenario: --archive and --campaign name entries of the directory that holds --roots: \
             the run record names each path relative to it\n",
            "{option} outside the campaign's directory"
        );
    }
    let [archive, campaign, roots] = bench.paths();
    let given = [
        ["--archive", &archive],
        ["--campaign", &campaign],
        ["--roots", &roots],
    ];
    for left_out in 0..given.len() {
        let mut args = vec!["ks-upload", "run-1"];
        let kept = (0..given.len()).filter(|&at| at != left_out);
        args.extend(kept.flat_map(|at| given[at]));
        assert_eq!(
            refusal(&bench, &args),
            "run_scenario: a run needs --archive, --campaign and --roots\n",
            "without {}",
            given[left_out][0]
        );
    }
    for (name, link) in [
        ("run-1", false),
        ("run-1", true),
        ("run-1.harness", false),
        ("run-1.harness", true),
    ] {
        let entry = bench.at("roots").join(name);
        if link {
            symlink("absent", &entry).expect("a dangling link");
        } else {
            fs::create_dir(&entry).expect("the directory");
        }
        let taken = refused(&[]);
        assert!(
            taken.ends_with("run-1.harness exists: a run sweeps a new root\n"),
            "{name}, a link: {link}: {taken}"
        );
        if link {
            fs::remove_file(&entry).expect("the link");
        } else {
            fs::remove_dir(&entry).expect("the directory");
        }
    }
    fs::remove_file(bench.at("cgroup/cgroup.procs")).expect("the root's procs");
    let cgroup = refused(&[]);
    assert!(
        cgroup.contains(" holds no cgroup.procs: --cgroup-root names a delegated cgroup"),
        "{cgroup}"
    );
}

#[test]
fn a_top_given_through_a_link_is_resolved_once_for_the_judges_paths() {
    let name = "a_top_given_through_a_link_is_resolved_once_for_the_judges_paths";
    if !alone(module_path!(), name) {
        return;
    }
    let mut bench = Bench::new();
    std::os::unix::fs::symlink(bench.at("top"), bench.at("link")).expect("the link");
    bench.top = bench.at("link");
    let (code, _, err) = bench.run(&[]);
    assert_eq!((code, err.as_str()), (0, ""));
    let top = fs::canonicalize(bench.at("top")).expect("the top");
    let top = top.display();
    assert_eq!(
        bench.file("stand/places.ks-upload"),
        format!(
            "{top}|{top}/chaos/runs/run-1|{top}/chaos/receipts/.run-1.staging/ks-upload.json\n"
        ),
        "the judge runs in the resolved top and takes its paths under it"
    );
}

#[test]
fn a_complete_run_records_itself_writes_the_evidence_and_keeps_each_judges_receipt() {
    let name = "a_complete_run_records_itself_writes_the_evidence_and_keeps_each_judges_receipt";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let first = r#"/usr/bin/cp "${HOME%/stand}/top/chaos/runs/run-1/run.json" "$HOME/first.json" || exit 9"#;
    bench.set("act.listing", first);
    let made = r#"/usr/bin/mkdir "$3"; echo '{"build": "the root build"}' > "$3/sweep.json""#;
    bench.set("act.sweep", made);
    let (code, out, err) = bench.run(&[]);
    assert_eq!(err, "");
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: held\nks-one: held\n"
    );
    assert_eq!(code, 0);
    let record = bench.record();
    let shown = |name: &str| json::text(record.get(name).expect("the record's member"));
    assert_eq!(shown("complete"), "true");
    for (name, value) in [
        ("schema", "1"),
        ("run_id", r#""run-1""#),
        ("campaign", r#""run-1""#),
        ("scenario", r#""ks-upload""#),
        ("mode", r#""live""#),
        ("defect", r#""""#),
        ("profiles", r#"["upload"]"#),
        ("counts", r#"{"restarts":1}"#),
        ("workers", "2"),
        ("batch_s", "3"),
        ("for_s", "4"),
        ("deadline_s", "600"),
        (
            "listing",
            r#"{"upload":{"class":"live","cluster":false,"fails":null}}"#,
        ),
        ("listing_exit", "0"),
        ("sweep_exit", "0"),
        ("status_exit", "0"),
        ("status_refusal", "null"),
        ("confirm_exit", "0"),
        ("confirm_dispatch", r#""queue_empty""#),
        ("findings_exit", "0"),
        ("runs", r#"{"upload":{"first":0,"next":9}}"#),
        (
            "restored",
            r#"{"archive_verified":true,"cause":null,"left_a_process":0}"#,
        ),
        ("sweep_elapsed_s", "4.5"),
        ("deadline_fired", "false"),
        ("signal", "null"),
        ("error", "null"),
        ("harness", r#"{"chaos-run-scenario":"the harness digest"}"#),
        ("root_build", r#""the root build""#),
        ("environment", r#"["CAMPAIGN_CGROUP_ROOT","HOME"]"#),
        (
            "constants",
            r#"{"checkpoint_bytes":16777216,"judge_wait_s":600,"ledger_bytes":16777216,"line_bytes":16777216,"output_bytes":268435456,"poll_s":0.5,"receipt_bytes":16777216,"stop_wait_s":120}"#,
        ),
    ] {
        assert_eq!(shown(name), value, "{name}");
    }
    assert_eq!(
        shown("scenario_row"),
        format!(r#""{}""#, row_digest(&object(SCENARIO)))
    );
    let interpreter = format!(r#""chaos-run-scenario {}""#, env!("CARGO_PKG_VERSION"));
    assert_eq!(shown("interpreter"), interpreter);
    assert_eq!(shown("root"), r#""roots/run-1""#);
    assert_eq!(shown("archive"), r#""archive""#);
    assert_eq!(shown("cgroup_root"), r#""cgroup""#);
    let build = sha256(&bench.at("archive/build")).expect("the build's digest");
    assert_eq!(shown("archive_build_after"), format!(r#""{build}""#));
    assert_eq!(shown("system_build"), format!(r#""{build}""#));
    let staged = "roots/run-1.harness/campaign";
    let words = format!(
        r#"["{staged}","sweep","--root","roots/run-1","--archive","archive","--campaign","run-1","--profiles","upload","--workers","2","--batch","3","--for","4","--set","restarts=1"]"#
    );
    let commands = record.get("commands").expect("the commands");
    assert_eq!(json::text(member(commands, "sweep")), words);
    let seen = format!("unset|{}\n", bench.at("cgroup").display());
    for name in ["listing", "sweep", "sweep-status", "confirm", "findings"] {
        assert_eq!(
            bench.file(&format!("stand/environ.{name}")),
            seen,
            "{name} gets the admitted cgroup root and no variable outside the harness's list"
        );
    }
    let first = object(&bench.file("stand/first.json"));
    let early = |name: &str| json::text(first.get(name).expect("the first record's member"));
    assert_eq!(
        [
            early("complete"),
            early("listing_exit"),
            early("seconds"),
            early("commands")
        ],
        ["false", "null", "null", "{}"],
        "the record is on file with complete false when the first command starts"
    );
    let binary = sha256(&bench.at("campaign")).expect("the binary's digest");
    assert_eq!(
        shown("campaign_binary"),
        format!(
            r#"{{"path":"campaign","sha256":"{binary}","sha256_after":"{binary}","source_sha256_after":"{binary}","staged":"{staged}"}}"#
        )
    );
    let Some(Value::Float(seconds)) = record.get("seconds") else {
        panic!("the record's seconds are a float");
    };
    assert!(
        *seconds > 0.0 && (seconds * 1000.0).round() / 1000.0 == *seconds,
        "{seconds} is the run's time, rounded to three places"
    );
    let text = bench.file("top/chaos/runs/run-1/run.json");
    assert!(
        text.starts_with("{\n  \"archive\": ") && text.ends_with("\n}\n"),
        "sorted keys, indent 2"
    );
    let place = bench.scratch.0.to_str().expect("a UTF-8 path");
    assert!(!text.contains(place), "the record names no path: {text}");
    assert!(!crate::hook::host_value(&text), "{text}");
    let swept = format!("--root {place}/roots/run-1 --archive {place}/archive ");
    let given = bench.file("stand/args.sweep");
    assert!(
        given.contains(&swept),
        "the command gets whole paths: {given}"
    );
    let mut evidence: Vec<String> = fs::read_dir(bench.at("top/chaos/runs/run-1"))
        .expect("the evidence directory")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    evidence.sort();
    let files = [
        "findings.json",
        "history.jsonl",
        "run.json",
        "suspects.jsonl",
        "sweep-status.json",
    ];
    assert_eq!(evidence, files);
    for row in ["ks-upload", "ks-one"] {
        let receipt = object(&bench.file(&format!("top/chaos/receipts/run-1/{row}.json")));
        let key = json::text(receipt.get("key").expect("the receipt's key"));
        assert!(
            key.contains(r#""outcome":"held""#) && key.contains(r#""run.json":""#),
            "{key}"
        );
    }
    assert!(
        !bench.at("top/chaos/receipts/.run-1.staging").exists(),
        "the staging directory is removed"
    );
    assert_eq!(
        bench
            .file("stand/args.sweep")
            .matches("--set restarts=1")
            .count(),
        1
    );
    assert!(!bench.file("stand/args.listing").contains("SECRET"));
}

#[test]
fn a_run_whose_judge_decides_nothing_is_exit_3_and_a_broken_invariant_is_exit_1() {
    let name = "a_run_whose_judge_decides_nothing_is_exit_3_and_a_broken_invariant_is_exit_1";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.receipt("ks-one", "broken", "control", "k9");
    bench.receipt("ks-upload", "held", "control", "k9");
    bench.set("exit.ks-one", "1");
    let (code, out, err) = bench.run(&["--control", "k9"]);
    assert_eq!(err, "");
    assert!(out.ends_with("ks-upload: held\nks-one: broken\n"), "{out}");
    assert_eq!(code, 1);
    assert_eq!(
        json::text(bench.record().get("mode").expect("the mode")),
        r#""control""#
    );
    assert_eq!(
        json::text(bench.record().get("profiles").expect("the profiles")),
        r#"["upload"]"#
    );
}

#[test]
fn a_sweep_that_refuses_its_root_is_recorded_complete_and_judged() {
    let name = "a_sweep_that_refuses_its_root_is_recorded_complete_and_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("exit.sweep", "2");
    let limit = "aggregate memory of 28 workers exceeds the limit of";
    let ancestor = "/sys/fs/cgroup/user.slice/user-1000.slice";
    let act = format!(
        r#"echo "the root $3 is refused" >&2; echo "campaign sweep: {limit} {ancestor}" >&2; echo "the directory ${{3%/roots/*}} holds the roots of uid=1000" >&2"#
    );
    bench.set("act.sweep", &act);
    bench.set("exit.sweep-status", "1");
    bench.receipt("ks-upload", "invalid", "live", "");
    bench.set("exit.ks-upload", "2");
    fs::remove_file(bench.at("stand/receipt.ks-one")).expect("the receipt");
    let (code, out, err) = bench.run(&[]);
    let unkept = "run_scenario: the receipt of ks-one was not kept: cannot read ";
    assert!(
        err.starts_with(unkept) && err.ends_with("ks-one.json: it does not exist\n"),
        "{err}"
    );
    assert!(
        out.ends_with("ks-upload: invalid\nks-one: no receipt: the judge decided nothing\n"),
        "{out}"
    );
    assert_eq!(code, 3);
    let record = bench.record();
    assert_eq!(record.get("complete"), Some(&Value::Bool(true)));
    assert_eq!(json::text(record.get("sweep_exit").expect("the exit")), "2");
    assert_eq!(
        bench.file("top/chaos/runs/run-1/sweep-refusal.txt"),
        format!(
            "the root roots/run-1 is refused\ncampaign sweep: {limit} <path>\n\
             the directory <path> holds the roots of uid=<user>\n"
        )
    );
    assert_eq!(
        bench.file("top/chaos/receipts/run-1/ks-one.json"),
        "<absent>"
    );
}

#[test]
fn a_stop_signal_ends_the_sweep_and_stands_in_the_record_and_the_run_is_judged() {
    let name = "a_stop_signal_ends_the_sweep_and_stands_in_the_record_and_the_run_is_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set(
        "act.sweep",
        r#"/usr/bin/mkdir "$3"; kill -TERM "$PPID"; exec /usr/bin/sleep 600"#,
    );
    bench.receipt("ks-upload", "incomplete", "live", "");
    bench.receipt("ks-one", "incomplete", "live", "");
    bench.set("exit.ks-upload", "3");
    bench.set("exit.ks-one", "3");
    let (code, out, err) = bench.run(&[]);
    assert_eq!(err, "run_scenario: stopped by signal 15\n");
    assert!(
        out.ends_with("ks-upload: incomplete\nks-one: incomplete\n"),
        "{out}"
    );
    assert_eq!(code, 3);
    let record = bench.record();
    let shown = |name: &str| json::text(record.get(name).expect("the record's member"));
    assert_eq!(
        (shown("signal"), shown("complete")),
        ("15".to_owned(), "false".to_owned())
    );
    assert_eq!(shown("sweep_exit"), "-15");
    assert_eq!(
        shown("restored"),
        r#"{"archive_verified":false,"cause":null,"left_a_process":0}"#
    );
    let evidence = fs::read_dir(bench.at("top/chaos/runs/run-1"))
        .expect("the evidence")
        .count();
    assert_eq!(evidence, 1, "a stopped run holds run.json alone");
}

#[test]
fn a_fault_in_the_sweep_stands_in_the_record_and_the_run_is_judged() {
    let name = "a_fault_in_the_sweep_stands_in_the_record_and_the_run_is_judged";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("out.listing", "[]");
    bench.receipt("ks-upload", "incomplete", "live", "");
    bench.receipt("ks-one", "incomplete", "live", "");
    bench.set("exit.ks-upload", "3");
    bench.set("exit.ks-one", "3");
    let seen = || Seen {
        top: bench.at("top"),
        first: None,
        bytes: Vec::new(),
    };
    let (mut out, mut err) = (seen(), seen());
    let [archive, campaign, roots] = bench.paths();
    let mut args = vec!["ks-upload", "run-1", "--archive", &archive];
    args.extend(["--campaign", &campaign, "--roots", &roots]);
    let code = bench.harness_into(&args, &mut out, &mut err);
    let standing = Seen::standing(&bench.at("top"));
    assert_eq!(standing.1, ["ks-one.json", "ks-upload.json"]);
    for (stream, first) in [("output", out.first), ("error", err.first)] {
        assert_eq!(
            first.as_ref(),
            Some(&standing),
            "the first line of standard {stream} follows the last record and the receipts"
        );
    }
    let text = |bytes| String::from_utf8(bytes).expect("the harness writes UTF-8");
    let (out, err) = (text(out.bytes), text(err.bytes));
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: incomplete\nks-one: incomplete\n",
        "both judges run behind the fault"
    );
    let early = "run_scenario: the run stopped early: RunError: campaign sim capabilities printed no \
                 capability listing\n";
    assert!(err.starts_with(early), "{err}");
    assert_eq!(code, 3);
    let record = bench.record();
    let error = "RunError: campaign sim capabilities printed no capability listing";
    assert_eq!(record.get("error"), Some(&Value::String(Text::from(error))));
    assert_eq!(record.get("complete"), Some(&Value::Bool(false)));
    let binary = json::text(record.get("campaign_binary").expect("the binary"));
    assert!(binary.contains(r#""sha256_after":null"#), "{binary}");
}

#[test]
fn a_run_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does() {
    let name = "a_run_under_an_ignored_sigchld_reads_each_exit_as_0_as_the_script_does";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("exit.listing", "7");
    bench.set("exit.confirm", "9");
    bench.set("exit.ks-one", "2");
    // SAFETY: this process runs the case alone, and `SIG_IGN` is a valid disposition.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR);
    let (code, out, err) = bench.run(&[]);
    // SAFETY: as above; the case sets back the disposition it found.
    unsafe { libc::signal(libc::SIGCHLD, previous) };
    assert_eq!(err, "");
    assert_eq!(
        out,
        "ks-upload was judged by chaos-judge-validity under the-top\nks-one was judged by \
         chaos-judge-invariant under the-top\nks-upload: held\nks-one: held\n"
    );
    assert_eq!(code, 0);
    for exit in [
        "listing_exit",
        "sweep_exit",
        "confirm_exit",
        "findings_exit",
    ] {
        assert_eq!(recorded(&bench, exit), "0", "{exit}");
    }
    assert_eq!(recorded(&bench, "complete"), "true");
}

fn recorded(bench: &Bench, name: &str) -> String {
    json::text(bench.record().get(name).expect("the record's member"))
}

#[test]
fn a_binary_that_changed_at_its_path_during_the_run_makes_the_run_incomplete() {
    let name = "a_binary_that_changed_at_its_path_during_the_run_makes_the_run_incomplete";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("act.findings", r#"echo >> "${HOME%/stand}/campaign""#);
    let binary = sha256(&bench.at("campaign")).expect("the binary's digest");
    bench.run(&[]);
    let changed = sha256(&bench.at("campaign")).expect("the changed binary's digest");
    assert_ne!(binary, changed);
    let after = recorded(&bench, "campaign_binary");
    let digests = format!(
        r#""sha256":"{binary}","sha256_after":"{binary}","source_sha256_after":"{changed}""#
    );
    assert!(after.contains(&digests), "{after}");
    assert_eq!(recorded(&bench, "findings_exit"), "0");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn a_binary_that_left_its_path_records_neither_digest_and_its_fault() {
    let name = "a_binary_that_left_its_path_records_neither_digest_and_its_fault";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set("act.findings", r#"/usr/bin/rm "${HOME%/stand}/campaign""#);
    bench.run(&[]);
    let after = recorded(&bench, "campaign_binary");
    assert!(
        after.contains(r#""sha256_after":null,"source_sha256_after":null"#),
        "{after}"
    );
    let error = recorded(&bench, "error");
    assert_eq!(
        error,
        r#""RunError: cannot read campaign: it does not exist""#
    );
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn the_rows_deadline_stops_the_sweep_and_stands_in_the_record() {
    let name = "the_rows_deadline_stops_the_sweep_and_stands_in_the_record";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let ledger = bench.file("top/chaos/ledger.json");
    assert!(ledger.contains(r#""deadline_s": 600"#));
    let ledger = ledger.replace(r#""deadline_s": 600"#, r#""deadline_s": 1"#);
    fs::write(bench.at("top/chaos/ledger.json"), ledger).expect("the ledger");
    bench.set(
        "act.sweep",
        r#"/usr/bin/mkdir "$3"; exec /usr/bin/sleep 600"#,
    );
    let (_, _, err) = bench.run(&[]);
    assert!(
        err.starts_with("run_scenario: the run passed its deadline of 1 s\n"),
        "{err}"
    );
    assert_eq!(recorded(&bench, "deadline_fired"), "true");
    assert_eq!(recorded(&bench, "signal"), "null");
    assert_eq!(recorded(&bench, "sweep_exit"), "-15");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn a_process_in_a_group_the_run_did_not_make_is_added_to_the_restoration_count() {
    let name = "a_process_in_a_group_the_run_did_not_make_is_added_to_the_restoration_count";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let other = r#"/usr/bin/mkdir "$3" "$CAMPAIGN_CGROUP_ROOT/controller"
echo 5 > "$CAMPAIGN_CGROUP_ROOT/controller/cgroup.procs""#;
    bench.set("act.sweep", other);
    let (code, _, err) = bench.run(&[]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        recorded(&bench, "restored"),
        r#"{"archive_verified":true,"cause":null,"left_a_process":1}"#
    );
    assert_eq!(recorded(&bench, "complete"), "true");
}

#[test]
fn a_stop_behind_the_sweep_leaves_a_run_whose_commands_all_returned_0_incomplete() {
    let name = "a_stop_behind_the_sweep_leaves_a_run_whose_commands_all_returned_0_incomplete";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    bench.set(
        "act.findings",
        r#"trap '' TERM; kill -TERM "$PPID"; /usr/bin/sleep 0.5"#,
    );
    let (_, _, err) = bench.run(&[]);
    assert!(
        err.starts_with("run_scenario: stopped by signal 15\n"),
        "{err}"
    );
    assert_eq!(recorded(&bench, "findings_exit"), "0");
    assert_eq!(recorded(&bench, "signal"), "15");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn the_cgroup_root_option_stands_ahead_of_the_variable() {
    let name = "the_cgroup_root_option_stands_ahead_of_the_variable";
    if !alone(module_path!(), name) {
        return;
    }
    let mut bench = Bench::new();
    bench.variable = "stand";
    let cgroup = bench.at("cgroup");
    let cgroup = cgroup.to_str().expect("a UTF-8 path");
    let (code, _, err) = bench.run(&["--cgroup-root", cgroup]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(recorded(&bench, "cgroup_root"), r#""cgroup""#);
    assert_eq!(
        bench.file("stand/environ.sweep"),
        format!("unset|{cgroup}\n"),
        "the command gets the option's root"
    );
}

/// Each line: a value of `COLUMNS`, `unset` for none, then the SHA-256 and the length of what the
/// frozen script wrote on standard output for `--help` and on standard error for `--bogus`. The
/// script ran as `python3 -I -B` from a copy named `chaos-run-scenario` with standard output on a
/// file. The test checks exit status 2 separately for each invocation.
const WIDTHS: &str = "\
unset|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
0|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
1|c86172576663287e1fa5e940ede3726b54ee83d897af17fc738f827fb58a45bc|1056|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
5|c86172576663287e1fa5e940ede3726b54ee83d897af17fc738f827fb58a45bc|1056|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
13|c86172576663287e1fa5e940ede3726b54ee83d897af17fc738f827fb58a45bc|1056|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
14|7735d9accdfe8b2beaa1c5cba176fd85ae5e1ecd0a1b3b97156487166de72836|1056|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
20|c5e74d2210db2c48405da96ca766b00924b4985349e88cc1fbd6099904bca74d|1009|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
21|08213cc45be48c0603be92d5299af7061c24701b695fed5e205aac0a433f1da2|1004|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
22|cf4486e9d9e907f2615720f2fccc9d9fc65e9cd07a8af293ddb437cb4b141e57|991|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
23|9e57858566d6aafa02b0c8fc64b1b4e13f6f7800dac5f93c1e11ffe6bcdb0ac8|979|d18827fb163ce89dd873b7262eab7884a4793abd15fda02fc48adf19d4810357|309\n\
24|97ebf742919fdb20f100b66ce81caf2c914212ef5efd1c15f5d151543fc45856|972|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
25|c15067733c9e8f88690293f45f52c1d41667f1e4a8f35dedfff199f403a4ec93|968|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
26|548dc70b15d5e8ea047a1fa05547584f161aec7aed5b322b42c269f09b24fabe|960|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
27|bd65ec1a28cd25eab6bc6b913df73af2ebc2f79cffeeae09dd556b64ce61659e|984|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
28|538e3649bd93805792b7e23a97db7be7cf27d3ba3958c6dc80dae604ae02e206|1008|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
29|4fb5ae8df66e939802c6e8c8a884c1405a32951494f49ab62ad41e6724e28358|1032|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
30|61e610e86f7a4ef18438b904b4a351e0ac3fdd4c911347ae360086b2a780d769|1056|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
31|14e1c752ed5d1b1b1c7bc6a1fba7207097006571b70e4b239529a48835806386|1080|2a49a2938cc9f1db49411b89c0572a4fca74d20d9ac02b254fe72221606b4922|302\n\
32|f46ac24bc3776b25b06acb460ceacecc1260cab28a1d742c2bb440e9a75ef34d|1097|c5857769ebd39a581ba3852e3ef58a9249dec34d16440a54b5e41c32a2f4486b|295\n\
33|d504b26029ac1504c0ffcd55524c9c8560867f8dc555ef10df61d91ecc960620|1121|c5857769ebd39a581ba3852e3ef58a9249dec34d16440a54b5e41c32a2f4486b|295\n\
34|50e6522302b967fbcb5a957a5110eb69152d4609f51c8b999dc4ebc4f5063dde|1145|c5857769ebd39a581ba3852e3ef58a9249dec34d16440a54b5e41c32a2f4486b|295\n\
35|329d678991175d5c469e41955201e8d1ae493de9d87cd2217fc5226e6dca3364|1157|c5857769ebd39a581ba3852e3ef58a9249dec34d16440a54b5e41c32a2f4486b|295\n\
36|cdf02e3f92fbf427578c9e2a18f7779ccd27ea5d101b937f80d15bd5cadd342f|1327|5d22e1f87ff58b3f706618eb5e70dd53c490c380a185b8fde5b3415e5bf6996d|454\n\
38|5ea74040742f9b2206f28e1c4fb2acd8de0bf3dd4273167165fabe97ef2df33c|1375|5d22e1f87ff58b3f706618eb5e70dd53c490c380a185b8fde5b3415e5bf6996d|454\n\
40|622401104afbf0c2161f3f509fcf2cbcd6c0644a779320b4e5746c1f3f213911|1407|5d22e1f87ff58b3f706618eb5e70dd53c490c380a185b8fde5b3415e5bf6996d|454\n\
42|91973db96cf3b411d82638b18fee094b194ea99b4f815032e8f2a7d3a5eb0b05|1436|5d22e1f87ff58b3f706618eb5e70dd53c490c380a185b8fde5b3415e5bf6996d|454\n\
44|e2d005600f182db429c1f1e8ea0f6cb86d5485ffaaa95124828f663f35f84f85|1438|21f9570ab251422cf974f8d58840a90007b23fb45d043023035069854ad7989b|428\n\
45|13f9f77268666ed2907a96b7ee45ab09d473f22a07d091a7b0a42c181c126f85|1440|21f9570ab251422cf974f8d58840a90007b23fb45d043023035069854ad7989b|428\n\
46|c345f8e022feb68bf674584b6ab4bd1c2ed26cf88b575f1317bb54e9d3ee4206|1464|21f9570ab251422cf974f8d58840a90007b23fb45d043023035069854ad7989b|428\n\
48|e0855e577fc9cde604d4e31b9d4d0f077baaf51ddefa9341bc7f14be9f2b3e13|1415|21f9570ab251422cf974f8d58840a90007b23fb45d043023035069854ad7989b|428\n\
50|97102110e2a846309f2b1309ddafe8a937ce1ad9154ddd343979100a52982623|1368|21f9570ab251422cf974f8d58840a90007b23fb45d043023035069854ad7989b|428\n\
55|41c7ef812b8340689b2e2402ff2bbba2a522396b38d2949580d179f80788e21b|1292|dca92cc6a5ce393fd5a5a5c5ffd62fa9271e957d70b5756abb4158571765b4c3|402\n\
60|05bcc1cd31b3008cb6c735faafbe3acea7eb3ce9cb2310d93dcf2d9f3b32ce8e|1172|dca92cc6a5ce393fd5a5a5c5ffd62fa9271e957d70b5756abb4158571765b4c3|402\n\
65|bc43d8e073a7a34b20831bbb63ce428e8bb3053701344a91e6ca09560a66c6f7|1146|ae359d7a11f3f8ae001cbee942415a56b910b9d8eceae4b852c47897394e1c4c|376\n\
70|423bc769f6aefda9f205903d0360b750715a44ab85440240f99d369edb2690b0|1120|e4a5bd6cf25799d5fb5e1074ae90357fd58214445389a347cff4ac858721d914|350\n\
75|724360670f68e4c783a6b8a179807915c25a3e60116ac1af46b29d0c5001550a|1071|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
79|53be31396f1d435b417a8d1947f37b385802ee969e5a9746c93420768f84186b|1070|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
80|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
81|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
90|ff7779b5611c97e2f3c69a97cb41f776ffb465ebf9258c23acceaa872b8bad38|998|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
100|5dbc84598ca5d3c67e88c43004ce928a78b57121e625116dde3a7f808b1598a5|948|888150e0440124b56f504bcb4d8edbcee76d29c75cb77f551e487e77e541a60b|298\n\
101|5dbc84598ca5d3c67e88c43004ce928a78b57121e625116dde3a7f808b1598a5|948|888150e0440124b56f504bcb4d8edbcee76d29c75cb77f551e487e77e541a60b|298\n\
102|5dbc84598ca5d3c67e88c43004ce928a78b57121e625116dde3a7f808b1598a5|948|888150e0440124b56f504bcb4d8edbcee76d29c75cb77f551e487e77e541a60b|298\n\
103|7856f59a18666f14920eb143378c99cdfda5f7e860053c5c3c0fda473cd54c8d|948|888150e0440124b56f504bcb4d8edbcee76d29c75cb77f551e487e77e541a60b|298\n\
104|7856f59a18666f14920eb143378c99cdfda5f7e860053c5c3c0fda473cd54c8d|948|888150e0440124b56f504bcb4d8edbcee76d29c75cb77f551e487e77e541a60b|298\n\
110|d7d9158f65e2b755919b63d9c5161f3a0e25497a936d5def20a1bacd83cb0f15|948|f95b5d99bb0526e21d7ff4672745e520c9b65c5c2be3179630794d0311224cee|298\n\
120|b3d847dead034bda2f85b7c4d8f03b56ecb65ff5ad6c05c7dbbe99419e633f09|949|f95b5d99bb0526e21d7ff4672745e520c9b65c5c2be3179630794d0311224cee|298\n\
137|e22c04cab32bb5d5c99895ca8bcd1a113f84148bc00d6e8d4dd29e6127c9decd|948|90ebab3fe822cf64f7f6dde78bb2bec1c7b8e421bed1853975e19094ffeaee06|298\n\
138|e22c04cab32bb5d5c99895ca8bcd1a113f84148bc00d6e8d4dd29e6127c9decd|948|90ebab3fe822cf64f7f6dde78bb2bec1c7b8e421bed1853975e19094ffeaee06|298\n\
139|e22c04cab32bb5d5c99895ca8bcd1a113f84148bc00d6e8d4dd29e6127c9decd|948|90ebab3fe822cf64f7f6dde78bb2bec1c7b8e421bed1853975e19094ffeaee06|298\n\
140|e22c04cab32bb5d5c99895ca8bcd1a113f84148bc00d6e8d4dd29e6127c9decd|948|90ebab3fe822cf64f7f6dde78bb2bec1c7b8e421bed1853975e19094ffeaee06|298\n\
141|4bf0ae964d02e1ed04fa638c1308d49373fde5922475e7d1b1e4ac583eca8493|948|90ebab3fe822cf64f7f6dde78bb2bec1c7b8e421bed1853975e19094ffeaee06|298\n\
150|9a3d58cd9b372fb6ff696da43184cc7b543dbe36eda529b0cbdf987389191796|922|3fc01771fc939550095153fc8e0e67b901dff66edb68367de1debf5932729335|272\n\
200|1021bb21806e070f6f2cac7d65e863ec046a304c3b5fad0b35e534a9f2b8d6b6|872|e49efe1a45e24d72c210a4c188c079e364d8bc2de45244dbfa6c21d99378ba27|246\n\
1000|1021bb21806e070f6f2cac7d65e863ec046a304c3b5fad0b35e534a9f2b8d6b6|872|e49efe1a45e24d72c210a4c188c079e364d8bc2de45244dbfa6c21d99378ba27|246\n\
abc|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
\x2060\x20|05bcc1cd31b3008cb6c735faafbe3acea7eb3ce9cb2310d93dcf2d9f3b32ce8e|1172|dca92cc6a5ce393fd5a5a5c5ffd62fa9271e957d70b5756abb4158571765b4c3|402\n\
6_0|05bcc1cd31b3008cb6c735faafbe3acea7eb3ce9cb2310d93dcf2d9f3b32ce8e|1172|dca92cc6a5ce393fd5a5a5c5ffd62fa9271e957d70b5756abb4158571765b4c3|402\n\
+70|423bc769f6aefda9f205903d0360b750715a44ab85440240f99d369edb2690b0|1120|e4a5bd6cf25799d5fb5e1074ae90357fd58214445389a347cff4ac858721d914|350\n\
-5|2fdce5dcff7462275e325bad83d3ae0cd48da8bfabb6243d0f5921cd52fd9c5c|1046|e8b5dd74e5a8e7597a59de41a1dafabfcb35d7e409b39463f3a708212c72a755|324\n\
";

#[test]
fn the_usage_and_the_help_wrap_at_the_width_columns_names_as_the_script_wraps_them() {
    let bench = Bench::new();
    let start = Start {
        top: &bench.top,
        tool: "chaos-run-scenario",
        digest: "the harness digest",
        judges: &JUDGES,
        program: &bench.program,
    };
    let said = |columns: &str, word: &str| {
        let named = (OsString::from("COLUMNS"), OsString::from(columns));
        let named = (columns != "unset").then_some(named);
        let environ: Environ = named.into_iter().collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let args = [OsString::from(word)];
        let built = crate::chaos_harness::tests::built;
        let code = run_under(&start, &args, &environ, tree, built, &mut out, &mut err);
        assert_eq!(code, 2, "COLUMNS={columns} {word}");
        (out, err)
    };
    let shown = |bytes: &[u8]| (crate::python::hexdigest(bytes), bytes.len().to_string());
    let mut rows = 0;
    for line in WIDTHS.lines() {
        let fields: Vec<&str> = line.split('|').collect();
        let [columns, help, help_length, error, error_length] = fields[..] else {
            panic!("a row holds five fields: {line}");
        };
        let (out, err) = said(columns, "--help");
        let text = String::from_utf8_lossy(&out).into_owned();
        assert_eq!(
            (shown(&out), err.len()),
            ((help.to_owned(), help_length.to_owned()), 0),
            "COLUMNS={columns} --help:\n{text}"
        );
        let (out, err) = said(columns, "--bogus");
        let text = String::from_utf8_lossy(&err).into_owned();
        assert_eq!(
            (shown(&err), out.len()),
            ((error.to_owned(), error_length.to_owned()), 0),
            "COLUMNS={columns} --bogus:\n{text}"
        );
        rows += 1;
    }
    assert_eq!(rows, 60);
}

#[test]
fn a_fault_of_a_run_stands_in_its_record_with_a_user_s_number_redacted() {
    let name = "a_fault_of_a_run_stands_in_its_record_with_a_user_s_number_redacted";
    if !alone(module_path!(), name) {
        return;
    }
    let bench = Bench::new();
    let unlisted = r#"/usr/bin/mkdir "$3" "$CAMPAIGN_CGROUP_ROOT/uid=1000""#;
    bench.set("act.sweep", unlisted);
    let (_, _, err) = bench.run(&[]);
    let error = recorded(&bench, "error");
    assert!(err.contains("uid=1000"), "{err}");
    assert!(error.contains("uid=<user>"), "{error}");
    assert!(!error.contains("1000"), "{error}");
    assert_eq!(recorded(&bench, "complete"), "false");
}

#[test]
fn a_fault_s_text_in_the_record_is_placed_and_redacted_whole_and_cut_last() {
    let places = [(Text::from("/mnt/campaigns/place/"), Text::new())];
    let fault = |words: String| Fault::from(crate::chaos_harness::files::RunError::new(words));
    let filler = "y".repeat(1970);
    let across = fault(format!(
        "{filler} cannot read /mnt/campaigns/place/roots/run-1/sweep.json"
    ));
    assert_eq!(
        error_of(&across.shown(), &places).to_string(),
        format!("RunError: {filler} cannot read roots/r"),
        "the place's text stands across code point 2,000 of the fault's text"
    );
    let outside = fault(String::from(
        "cannot read /mnt/campaigns/place/campaign: held by /home/someone/lock, uid=1000",
    ));
    assert_eq!(
        error_of(&outside.shown(), &places).to_string(),
        "RunError: cannot read campaign: held by <path> uid=<user>"
    );
}

#[test]
fn the_width_is_the_terminals_where_columns_names_no_whole_number_above_0() {
    let columns = |value: &str| vec![(OsString::from("COLUMNS"), OsString::from(value))];
    assert_eq!(width(&Vec::new(), None), 78);
    assert_eq!(width(&Vec::new(), Some(132)), 130);
    assert_eq!(width(&Vec::new(), Some(0)), -2);
    assert_eq!(width(&columns("0"), Some(132)), 130);
    assert_eq!(width(&columns("-5"), Some(132)), 130);
    assert_eq!(width(&columns("wide"), Some(40)), 38);
    assert_eq!(width(&columns("60"), Some(132)), 58);
    assert_eq!(width(&columns(" 6_0 "), None), 58);
    let huge = "9".repeat(40);
    assert_eq!(width(&columns(&huge), None), i64::MAX - 2);
}

/// `deep` runs the harness with one document of the stand-in campaign nested `depth` levels and
/// returns the normalized `error` string, sorted evidence filenames, and `"as it stood"` if the
/// copied `suspects.jsonl` matches the input or `"sorted"` otherwise.
/// `shape` is `empty` for arrays alone, `scalar` for arrays around a number and `object` for
/// objects around a number. The sites `build`, `dispatch`, `elapsed` and `next` put the document
/// where the run record takes it whole: as the checkpoint's `build`, confirm's `dispatch`, the
/// status's `elapsed_s` and the `next` of the status's entry for `upload`.
fn deep(site: &str, shape: &str, depth: usize) -> (String, Vec<String>, String) {
    let (bench, suspects) = deep_run(site, shape, depth);
    let error = bench.record().get("error").map(python::str_3_9);
    let error = error.map(|error| error.to_string().replace("roots/run-1", "<R>"));
    let listed = fs::read_dir(bench.at("top/chaos/runs/run-1")).expect("the evidence");
    let named = |entry: io::Result<fs::DirEntry>| entry.ok()?.file_name().into_string().ok();
    let mut evidence: Vec<String> = listed.filter_map(named).collect();
    evidence.sort();
    let copied = bench.file("top/chaos/runs/run-1/suspects.jsonl");
    let kept = match copied == suspects {
        true => String::from("as it stood"),
        false => String::from("sorted"),
    };
    (error.unwrap_or_default(), evidence, kept)
}

fn nested(shape: &str, depth: usize) -> String {
    match shape {
        "object" => format!("{}1{}", r#"{"a":"#.repeat(depth), "}".repeat(depth)),
        "scalar" => format!("{}1{}", "[".repeat(depth), "]".repeat(depth)),
        _ => format!("{}{}", "[".repeat(depth), "]".repeat(depth)),
    }
}

/// `deep_run` runs the harness as [`deep`] describes and returns its bench with the text of the
/// root's `suspects.jsonl`.
fn deep_run(site: &str, shape: &str, depth: usize) -> (Bench, String) {
    let bench = Bench::new();
    let nested = nested(shape, depth);
    let listing = r#"{"capabilities": "profile: upload class=live\n""#;
    let status = r#"{"elapsed_s": 5, "profiles": {"upload": {"next": 3}}"#;
    let (mut suspects, mut checkpoint) = (String::new(), String::from(r#"{"build": "b"}"#));
    match site {
        "listing" => bench.set("out.listing", &format!(r#"{listing}, "x": {nested}}}"#)),
        "status" => bench.set("out.sweep-status", &format!(r#"{status}, "x": {nested}}}"#)),
        "confirm" => {
            let report = format!(r#"{{"dispatch": "queue_empty", "x": {nested}}}"#);
            bench.set("out.confirm", &report);
        }
        "findings" => bench.set("out.findings", &format!(r#"{{"findings": {nested}}}"#)),
        "checkpoint" => checkpoint = format!(r#"{{"build": "b", "x": {nested}}}"#),
        "build" => checkpoint = format!(r#"{{"build": {nested}}}"#),
        "dispatch" => bench.set("out.confirm", &format!(r#"{{"dispatch": {nested}}}"#)),
        "elapsed" => {
            let entries = r#""profiles": {"upload": {"next": 3}}"#;
            let printed = format!(r#"{{"elapsed_s": {nested}, {entries}}}"#);
            bench.set("out.sweep-status", &printed);
        }
        "next" => {
            let entries = format!(r#""profiles": {{"upload": {{"next": {nested}}}}}"#);
            bench.set(
                "out.sweep-status",
                &format!(r#"{{"elapsed_s": 5, {entries}}}"#),
            );
        }
        _ => suspects = format!("{nested}\n"),
    }
    bench.set("suspects", &suspects);
    bench.set("checkpoint", &checkpoint);
    let sweep = r#"/usr/bin/mkdir "$3"; /usr/bin/cp "$HOME/suspects" "$3/suspects.jsonl"
/usr/bin/cp "$HOME/checkpoint" "$3/sweep.json""#;
    bench.set("act.sweep", sweep);
    bench.run(&[]);
    (bench, suspects)
}

/// Each row gives a document's place, its shape, the deepest nesting at which the frozen script
/// ran on with no error, and the record's `error` one level deeper. The script ran whole under
/// `python3 -I -B` with a stand-in campaign binary that printed the same documents.
#[test]
fn a_document_nested_past_the_scripts_walks_ends_the_run_with_the_scripts_error() {
    let name = "a_document_nested_past_the_scripts_walks_ends_the_run_with_the_scripts_error";
    if !alone(module_path!(), name) {
        return;
    }
    let frame = "RecursionError: maximum recursion depth exceeded";
    let call = "RecursionError: maximum recursion depth exceeded while calling a Python object";
    let array = " while decoding a JSON array from a unicode string";
    let unread =
        |file: &str, words: &str| format!("RunError: cannot read <R>{file}: {frame}{words}");
    let all = [
        "findings.json",
        "history.jsonl",
        "run.json",
        "suspects.jsonl",
        "sweep-status.json",
    ];
    let rows = [
        ("status", "empty", 496, frame.to_owned(), &all[2..3]),
        ("status", "scalar", 495, frame.to_owned(), &all[2..3]),
        ("status", "object", 495, frame.to_owned(), &all[2..3]),
        ("findings", "empty", 496, call.to_owned(), &all[1..]),
        ("findings", "scalar", 495, call.to_owned(), &all[1..]),
        ("findings", "object", 495, call.to_owned(), &all[1..]),
        (
            "listing",
            "empty",
            988,
            unread(".harness/listing.out", array),
            &all[2..3],
        ),
        (
            "listing",
            "object",
            987,
            unread(".harness/listing.out", ""),
            &all[2..3],
        ),
        (
            "confirm",
            "scalar",
            988,
            unread(".harness/confirm.out", array),
            &all[1..],
        ),
        (
            "confirm",
            "object",
            987,
            unread(".harness/confirm.out", ""),
            &all[1..],
        ),
        (
            "checkpoint",
            "empty",
            988,
            unread("/sweep.json", array),
            &all[2..3],
        ),
        (
            "checkpoint",
            "object",
            987,
            unread("/sweep.json", ""),
            &all[2..3],
        ),
    ];
    for (site, shape, taken, error, evidence) in rows {
        let (said, files, _) = deep(site, shape, taken);
        assert_eq!(
            (said.as_str(), files.join(" ")),
            ("None", all.join(" ")),
            "{site} {shape} {taken}"
        );
        let (said, files, _) = deep(site, shape, taken + 1);
        assert_eq!(
            (said, files.join(" ")),
            (error, evidence.join(" ")),
            "{site} {shape} {}",
            taken + 1
        );
    }
    let read = (frame.to_owned(), vec![String::from("run.json")]);
    let (said, files, _) = deep("status", "empty", 987);
    assert_eq!(
        (said, files),
        read,
        "the status's read takes 988 levels of arrays"
    );
    let (said, _, _) = deep("status", "empty", 988);
    assert_eq!(said, unread(".harness/sweep-status.out", array));
    let (said, _, _) = deep("status", "object", 986);
    assert_eq!(said, frame);
    let (said, _, _) = deep("status", "object", 987);
    assert_eq!(said, unread(".harness/sweep-status.out", ""));
    for (depth, kept) in [(495, "sorted"), (496, "as it stood"), (1200, "as it stood")] {
        let (said, files, copied) = deep("suspects", "object", depth);
        assert_eq!(
            (said.as_str(), files.join(" ")),
            ("None", all.join(" ")),
            "{depth}"
        );
        assert_eq!(copied, kept, "a suspects line of {depth} objects");
    }
}

/// Each row gives the input `site`, the `member` the run record takes whole, the document's
/// `shape`, the deepest nesting at which the frozen script wrote the record with that value and
/// `error` null, the evidence it then left, and the record's `error` and the evidence one level
/// deeper. The script ran whole under `python3 -I -B` with a stand-in campaign binary that
/// printed the same documents: one level beyond `taken`, the script's read of the document or
/// its walk of the status raised. The script encoded the record at both depths.
#[test]
fn a_deep_value_the_record_takes_whole_is_written_up_to_the_depth_the_scripts_read_ends_at() {
    let name =
        "a_deep_value_the_record_takes_whole_is_written_up_to_the_depth_the_scripts_read_ends_at";
    if !alone(module_path!(), name) {
        return;
    }
    let frame = "RecursionError: maximum recursion depth exceeded";
    let array = " while decoding a JSON array from a unicode string";
    let unread =
        |file: &str, words: &str| format!("RunError: cannot read <R>{file}: {frame}{words}");
    let all = [
        "findings.json",
        "history.jsonl",
        "run.json",
        "suspects.jsonl",
        "sweep-status.json",
    ];
    let (checkpoint, confirm) = ("/sweep.json", ".harness/confirm.out");
    let status = ".harness/sweep-status.out";
    let rows = [
        (
            "build",
            "root_build",
            "empty",
            988,
            &all[..],
            unread(checkpoint, array),
            &all[2..3],
        ),
        (
            "build",
            "root_build",
            "scalar",
            988,
            &all[..],
            unread(checkpoint, array),
            &all[2..3],
        ),
        (
            "build",
            "root_build",
            "object",
            987,
            &all[..],
            unread(checkpoint, ""),
            &all[2..3],
        ),
        (
            "dispatch",
            "confirm_dispatch",
            "empty",
            988,
            &all[1..],
            unread(confirm, array),
            &all[1..],
        ),
        (
            "dispatch",
            "confirm_dispatch",
            "scalar",
            988,
            &all[1..],
            unread(confirm, array),
            &all[1..],
        ),
        (
            "dispatch",
            "confirm_dispatch",
            "object",
            987,
            &all[1..],
            unread(confirm, ""),
            &all[1..],
        ),
        (
            "elapsed",
            "sweep_elapsed_s",
            "empty",
            987,
            &all[1..],
            unread(status, array),
            &all[2..3],
        ),
        (
            "elapsed",
            "sweep_elapsed_s",
            "scalar",
            987,
            &all[1..],
            unread(status, array),
            &all[2..3],
        ),
        (
            "elapsed",
            "sweep_elapsed_s",
            "object",
            986,
            &all[1..],
            unread(status, ""),
            &all[2..3],
        ),
        (
            "next",
            "runs",
            "empty",
            494,
            &all[..],
            frame.to_owned(),
            &all[2..3],
        ),
        (
            "next",
            "runs",
            "scalar",
            493,
            &all[..],
            frame.to_owned(),
            &all[2..3],
        ),
        (
            "next",
            "runs",
            "object",
            493,
            &all[..],
            frame.to_owned(),
            &all[2..3],
        ),
    ];
    for (site, member, shape, taken, kept, error, left) in rows {
        let (said, files, _) = deep(site, shape, taken);
        assert_eq!(
            (said.as_str(), files.join(" ")),
            ("None", kept.join(" ")),
            "{site} {shape} {taken}"
        );
        let (bench, _) = deep_run(site, shape, taken);
        let written = bench.file("top/chaos/runs/run-1/run.json");
        let opening = match shape {
            "object" => "{\n",
            _ => "[\n",
        };
        let start = match member {
            "runs" => format!("\"next\": {opening}"),
            member => format!("\n  \"{member}\": {opening}"),
        };
        let from = written.find(&start).expect("the record holds the member");
        let value = &written[from + start.len() - opening.len()..];
        let openings = value
            .lines()
            .take_while(|line| line.ends_with(['[', '{']))
            .count();
        let lines = match shape {
            "empty" => taken - 1,
            _ => taken,
        };
        assert_eq!(
            openings, lines,
            "{site} {shape} {taken}: the record's value"
        );
        let (said, files, _) = deep(site, shape, taken + 1);
        assert_eq!(
            (said, files.join(" ")),
            (error, left.join(" ")),
            "{site} {shape} {}",
            taken + 1
        );
    }
}
