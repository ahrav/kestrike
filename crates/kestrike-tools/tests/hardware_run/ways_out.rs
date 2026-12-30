use std::fs;

use kestrike_tools::json::{Object, Value};

use super::fixture::{ROW, State, at, text};
use super::{first_case, member, reset_role};
use crate::restart::executable;

const CHANNEL: &str = "spdk-containment";
const CHANNEL_CASE: &str = "storage::device::spdk::hardware_tests::\
    a_watchdog_expiry_during_a_pre_proof_stall_escalates_to_the_controller";

pub(super) fn runnable() -> (State, &'static str) {
    let (state, reset, _) = reset_role();
    (state, reset.profile)
}

fn failure(section: &kestrike_tools::json::Object) -> String {
    match member(section, "first_failure") {
        Value::String(failure) => failure.to_string(),
        other => panic!("the section records a first failure, not {other:?}"),
    }
}

#[test]
fn a_refused_registry_ends_the_role_with_exit_2_ahead_of_its_run_directory() {
    let (mut state, profile) = runnable();
    let control = state.lane(profile, &[]);
    assert_eq!(control.code, 0, "{}{}", control.out, control.err);
    fs::remove_dir_all(state.at("artifacts")).expect("the control's artifacts go");
    let refusal = "the registry was refused: a fixed answer";
    fs::write(state.at("refusal"), refusal).expect("the refusal is written");
    let observer = state.at("observer");
    let observer = observer.to_str().expect("UTF-8");
    let ran = state.lane(profile, &["--observer", observer, "--episode", "refused"]);
    let line = format!("{profile}/owner: not credited: {refusal}\n");
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (2, line.as_str(), "")
    );
    assert!(!state.at("artifacts").exists(), "the role opens no run");
    let log = fs::read_to_string(state.at("observer/refused.jsonl")).expect("the log reads");
    let [end] = log.lines().collect::<Vec<_>>()[..] else {
        panic!("one event, not {log}")
    };
    let end = super::fixture::parsed(end);
    assert_eq!(member(&end, "kind"), text("end"));
    assert_eq!(member(&end, "status"), Value::Integer(2_u64.into()));
}

#[test]
fn a_modified_tree_and_a_stray_untracked_file_each_end_the_role_uncredited_ahead_of_the_build() {
    for (name, change, sentence) in [
        ("tracked", "edited\n", "the role ran from a modified tree"),
        (
            "stray",
            "new\n",
            "the tree holds untracked files ['stray'] outside the artifacts",
        ),
    ] {
        let (mut state, profile) = runnable();
        fs::write(state.at("checkout").join(name), change).expect("the tree is changed");
        let ran = state.lane(profile, &[]);
        let line = format!("{profile}/owner: not credited: {sentence}\n");
        assert_eq!(
            (ran.code, ran.out.as_str()),
            (1, line.as_str()),
            "{}",
            ran.err
        );
        let section = ran.section();
        assert_eq!(failure(&section), sentence);
        assert_eq!(member(&section, "credited"), Value::Bool(false));
        assert_eq!(member(&section, "executable"), Value::Null, "{name}");
        assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    }
}

#[test]
fn a_failed_build_ends_the_role_with_exit_2_and_runs_no_case() {
    let (mut state, profile) = runnable();
    let cargo = fs::read_to_string(state.at("cargo")).expect("the stand-in reads");
    let failing = cargo.replacen("*) echo", "test) exit 7 ;;\n*) echo", 1);
    assert_ne!(failing, cargo, "the stand-in gains its failing arm");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &failing);
    let ran = state.lane(profile, &[]);
    let line = format!("{profile}/owner: not credited: the build exited 7\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (2, line.as_str()),
        "{}",
        ran.err
    );
    let section = ran.section();
    assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    assert_eq!(member(&section, "credited"), Value::Bool(false));
}

/// The role's two Cargo starts, `metadata` and the build, each carry `--locked`. A Cargo that refuses
/// the tree's lock at `metadata` ends the role with exit 2 ahead of the build and of every case.
#[test]
fn the_role_s_cargo_starts_are_locked_and_a_refused_lock_ends_the_role_at_metadata() {
    let (mut state, profile) = runnable();
    let cargo = fs::read_to_string(state.at("cargo")).expect("the stand-in reads");
    let log = state.at("cargo.log");
    let logged = format!(
        "[ \"$1\" = -V ] || echo \"$*\" >> '{}'\ncase \"$1\" in\n",
        log.to_str().expect("UTF-8")
    );
    let logging = cargo.replacen("case \"$1\" in\n", &logged, 1);
    assert_ne!(logging, cargo, "the stand-in gains its log");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &logging);
    let ran = state.lane(profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let starts = fs::read_to_string(&log).expect("the log reads");
    let starts: Vec<Vec<&str>> = starts
        .lines()
        .map(|line| line.split(' ').collect())
        .collect();
    let firsts: Vec<&str> = starts.iter().map(|words| words[0]).collect();
    assert_eq!(firsts, ["metadata", "test"]);
    for words in &starts {
        assert!(words.contains(&"--locked"), "{words:?}");
    }

    let refusing = logging.replacen(
        "metadata) ",
        "metadata) case \" $* \" in *' --locked '*) exit 101 ;; esac; ",
        1,
    );
    assert_ne!(refusing, logging, "the stand-in gains its refusal");
    fs::remove_file(state.at("cargo")).expect("the stand-in goes");
    executable(&state.at("cargo"), &refusing);
    fs::remove_file(&log).expect("the log goes");
    let ran = state.lane(profile, &[]);
    let line = format!("{profile}/owner: not credited: cargo metadata exited 101\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (2, line.as_str()),
        "{}",
        ran.err
    );
    let starts = fs::read_to_string(&log).expect("the log reads");
    assert_eq!(starts.lines().count(), 1, "{starts}");
    let section = ran.section();
    assert_eq!(member(&section, "cases"), Value::Array(Vec::new()));
    assert_eq!(member(&section, "credited"), Value::Bool(false));
}

/// `channel_state` returns a state whose containment profile runs on [`ROW`]. Its test executable
/// prints a census line, writes one request that names its mappings file to the requests FIFO,
/// reads the acknowledgement and prints the case's witnesses; its controller answers
/// `contain-endpoint` with the four lines that name the endpoint.
fn channel_state(requests: bool) -> State {
    let mut state = State::new();
    state.disposition(CHANNEL, "runs");
    let root = state.path.to_str().expect("UTF-8").to_owned();
    let listing = "if [ \"$1\" = --list ]; then\n    for last; do :; done\n    echo \"$last: test\"\n    exit 0\nfi\n";
    let exchange = if requests {
        "printf 'contain %s\\n' \"$KESTRIKE_MAPPINGS\" > \"$KESTRIKE_CONTROLLER_REQUESTS\"\n\
         read -r ack < \"$KESTRIKE_CONTROLLER_ACKS\"\n\
         [ \"$ack\" = \"contained $KESTRIKE_MAPPINGS\" ] || exit 3\n"
    } else {
        ""
    };
    let case = format!(
        "#!/bin/sh\n{listing}echo 'census before stall: holders 1'\necho 'stalled until the request'\n\
         {exchange}echo 'containment requests 1'\necho 'controller acknowledged true'\n\
         echo 'test {CHANNEL_CASE} ... ok'\necho\n\
         echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s'\n"
    );
    fs::remove_file(state.at("kestrike-stand-in")).expect("the stand-in goes");
    executable(&state.at("kestrike-stand-in"), &case);
    let controller = format!(
        "#!/bin/sh\n[ \"$1\" = contain-endpoint ] || exit 9\n\
         for word in fenced 'device contained' 'host contained' contained; do\n\
         echo \"$word {root}/mappings\"\ndone\n"
    );
    executable(&state.at("controller"), &controller);
    state
}

#[test]
fn a_channel_case_credits_with_one_acknowledged_exchange_and_is_unrun_with_no_controller() {
    let mut state = channel_state(true);
    let unrun = state.lane(CHANNEL, &[]);
    assert_eq!(unrun.code, 1, "{}{}", unrun.out, unrun.err);
    let sentence = format!(
        "{CHANNEL_CASE} unrun: no containment controller to fence the endpoint and contain the \
         device and host"
    );
    assert_eq!(failure(&unrun.section()), sentence);
    let controller = state.at("controller");
    let controller = controller.to_str().expect("UTF-8").to_owned();
    let ran = state.lane(CHANNEL, &["--controller", &controller, "--run-id", "ch"]);
    let verdict = format!("{CHANNEL}/owner: credited on platform row {ROW}\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, verdict.as_str()),
        "{}",
        ran.err
    );
    let case = first_case(&ran.section());
    let Value::Array(channel) = member(&case, "channel") else {
        panic!("the case records its channel: {case:?}")
    };
    let [Value::Object(exchange)] = channel.as_slice() else {
        panic!("one exchange, not {channel:?}")
    };
    let root = state.path.to_str().expect("UTF-8").to_owned();
    assert_eq!(
        member(exchange, "request"),
        text(&format!("contain {root}/mappings"))
    );
    assert_eq!(member(exchange, "acknowledged"), Value::Bool(true));
    assert_eq!(
        member(exchange, "census"),
        Value::Array(vec![text("census before stall: holders 1")])
    );
    let run = ran.receipt_path();
    let run = run
        .parent()
        .expect("the receipt stands in the run directory");
    let fifos: Vec<_> = fs::read_dir(run)
        .expect("the run directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .filter(|name| {
            let name = name.to_string_lossy();
            name.ends_with(".requests") || name.ends_with(".acks")
        })
        .collect();
    assert_eq!(fifos, Vec::<std::ffi::OsString>::new(), "the FIFOs go");
}

#[test]
fn a_channel_case_that_sends_no_request_is_uncredited_for_its_missing_exchange() {
    let mut state = channel_state(false);
    let controller = state.at("controller");
    let controller = controller.to_str().expect("UTF-8").to_owned();
    let ran = state.lane(CHANNEL, &["--controller", &controller]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let sentence =
        format!("{CHANNEL_CASE} made 0 containment exchanges, not one acknowledged with a census");
    assert_eq!(failure(&ran.section()), sentence);
}

pub(super) const RELEASE: &str = "prerequisites";
pub(super) const RELEASE_CASE: &str =
    "bind::group_hardware_tests::a_device_only_holder_refuses_release";

/// The mappings record of the release state's directory.
const RECORD: &str = "format=4\nnvme.bdf=0000:00:1e.0\nnvme.kind=ebs\n";

/// The SHA-256 of [`RECORD`]'s bytes, as `sha256sum` gives it.
pub(super) const RECORD_SHA256: &str =
    "3ce86b42c12d8078c16f6813508b6e414390d675984c614bc299ff01de07da21";

/// The bytes of another record, which a bind behind a release leaves at the same path.
const OTHER: &str = "format=4\nnvme.bdf=0000:00:1f.0\nnvme.kind=ebs\n";

/// The SHA-256 of [`OTHER`]'s bytes, as `sha256sum` gives it.
pub(super) const OTHER_SHA256: &str =
    "a92b3254b33ea492969dfa34efd20863289fe63879c58c278d391cb447426a04";

/// `release_state` returns a state whose profile `prerequisites` reads `runs` on [`ROW`], whatever
/// the committed manifest reads there, with one role,
/// `owner`, that holds the committed manifest's release case alone, which names
/// `KESTRIKE_RELEASE_STATE_DIR` and no `KESTRIKE_MAPPINGS`. The directory `state` holds [`RECORD`]
/// as its mappings file. Behind a listing, which leaves the file as it stands, the test executable
/// runs the shell lines `steps`, unlinks the mappings file, as a release that succeeds does, and
/// prints the case's passing lines. `steps` may call `digest`, which prints the SHA-256 of the
/// file as it then reads, and `replace`, which writes [`OTHER`] over it, as a release and a bind of
/// another record do; a step that sets `selected` and `released` has both printed as the case's two
/// `observe: ` lines on standard error, the second behind the unlink.
pub(super) fn release_state(steps: &str) -> State {
    release_ending(steps, "")
}

/// `release_ending` is [`release_state`] with the shell lines `behind`, which the test executable
/// runs behind its unlink of the mappings file and its second `observe: ` line, and ahead of its
/// passing lines: what `behind` leaves at the record's path is what the lane's read behind the
/// case finds there.
pub(super) fn release_ending(steps: &str, behind: &str) -> State {
    let mut state = State::new();
    let profile = at(at(&mut state.manifest, "profiles"), RELEASE);
    at(profile, "platforms").insert(ROW, text("runs"));
    let roles = at(profile, "roles");
    let Some(Value::Object(mut owner)) = roles.remove("host") else {
        panic!("the profile holds its role host")
    };
    let Some(Value::Array(cases)) = owner.get_mut("cases") else {
        panic!("the role holds its cases")
    };
    cases.truncate(1);
    assert!(
        matches!(&cases[0], Value::Object(case) if member(case, "id") == text(RELEASE_CASE)),
        "the role's first case is the release case: {cases:?}"
    );
    roles.insert("owner", Value::Object(owner));
    let root = state.path.to_str().expect("UTF-8").to_owned();
    state.environment = vec![(
        "KESTRIKE_RELEASE_STATE_DIR".to_owned(),
        format!("{root}/state"),
    )];
    fs::create_dir(state.at("state")).expect("the state directory is made");
    fs::write(state.at("state/mappings"), RECORD).expect("the record is written");
    let listing = "if [ \"$1\" = --list ]; then\n    for last; do :; done\n    echo \"$last: test\"\n    exit 0\nfi\n";
    let other = OTHER.replace('\n', "\\n");
    let case = format!(
        "#!/bin/sh\n{listing}\
         record=\"$KESTRIKE_RELEASE_STATE_DIR/mappings\"\n\
         digest() {{ /usr/bin/sha256sum \"$record\" | /usr/bin/cut -d' ' -f1; }}\n\
         replace() {{ printf '{other}' > \"$record\"; }}\n\
         selected=\nreleased=\n{steps}\
         [ -z \"$selected\" ] || echo \"observe: mappings-selected $selected\" >&2\n\
         /usr/bin/unlink \"$record\" || exit 3\n\
         [ -z \"$released\" ] || echo \"observe: mappings-released $released\" >&2\n{behind}\
         echo 'test {RELEASE_CASE} ... ok'\necho\n\
         echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s'\n"
    );
    fs::remove_file(state.at("kestrike-stand-in")).expect("the stand-in goes");
    executable(&state.at("kestrike-stand-in"), &case);
    state
}

/// The lane reads a release case's mappings file ahead of the case, finds none behind it and
/// relays the case's `observe: ` lines into the receipt, and the judge takes that null only with
/// the case's two events of the record the lane read: the digest of the record the case selected
/// its device from and of the record its release consumed, each of which the stand-in takes from
/// the file as it reads it. A case that runs on the record the lane read credits. A record
/// replaced behind the lane's read and ahead of the case's, a record replaced between the case's
/// read and its release, and a case that prints no line each leave the same null and earn no
/// credit. A judge that takes the null alone credits all four. Each run keeps its observer's log
/// in `observer` under the artifacts directory, where a sweep puts it by default: the log then
/// stands at `observer/<episode>.jsonl` in the directory that holds the receipt's own directory,
/// where a judge that holds a credited case to its exit event in that log finds it.
#[test]
fn a_release_case_credits_only_with_the_two_events_of_the_record_the_lane_read() {
    let credited = format!("{RELEASE}: credited on platform row {ROW}\n");
    let refused = no_end_digest();
    let lines = |selected: &'static str, released: &'static str| {
        vec![
            ("mappings-selected", selected),
            ("mappings-released", released),
        ]
    };
    for (steps, events, code, line) in [
        (
            "selected=$(digest)\nreleased=$(digest)\n",
            lines(RECORD_SHA256, RECORD_SHA256),
            0,
            &credited,
        ),
        (
            "replace\nselected=$(digest)\nreleased=$(digest)\n",
            lines(OTHER_SHA256, OTHER_SHA256),
            1,
            &refused,
        ),
        (
            "selected=$(digest)\nreplace\nreleased=$(digest)\n",
            lines(RECORD_SHA256, OTHER_SHA256),
            1,
            &refused,
        ),
        ("", Vec::new(), 1, &refused),
    ] {
        let mut state = release_state(steps);
        let observer = state.at("artifacts/observer");
        let observer = observer.to_str().expect("UTF-8").to_owned();
        let ran = state.lane(RELEASE, &["--observer", &observer]);
        if code == 0 {
            assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        }
        let case = first_case(&ran.section());
        let Value::Object(mappings) = member(&case, "mappings") else {
            panic!("the case records its mappings file: {case:?}")
        };
        assert_eq!(member(&mappings, "sha256"), text(RECORD_SHA256));
        assert_eq!(
            case.get("mappings_after"),
            Some(&Value::Null),
            "the lane reads no file behind the case"
        );
        assert!(!state.at("state/mappings").exists(), "the case unlinked it");
        let relayed: Vec<(Value, Value)> = match case.get("observed") {
            None => Vec::new(),
            Some(Value::Array(relayed)) => relayed
                .iter()
                .map(|event| match event {
                    Value::Object(event) => (member(event, "name"), member(event, "detail")),
                    other => panic!("an event is an object, not {other:?}"),
                })
                .collect(),
            Some(other) => panic!("the case's observed is a list, not {other:?}"),
        };
        let printed: Vec<(Value, Value)> = events
            .iter()
            .map(|(name, digest)| (text(name), text(digest)))
            .collect();
        assert_eq!(relayed, printed);
        let receipt = ran.receipt_path();
        assert_eq!(
            state.judge(RELEASE, &[&receipt]),
            (code, line.clone()),
            "{events:?}"
        );
    }
}

/// The stand-in's steps of a release that runs on the record the lane read: both of its lines
/// print the digest of the record as the stand-in reads it.
pub(super) const RELEASES: &str = "selected=$(digest)\nreleased=$selected\n";

/// The stand-in's shell lines of a release that leaves the record at its path: the first, among a
/// state's steps, copies the record aside ahead of the unlink, and the second, behind the
/// release, moves the copy back, so the lane's read behind the case finds the record's bytes.
pub(super) const KEPT: [&str; 2] = [
    "/usr/bin/cp \"$record\" \"$record.kept\"\n",
    "/usr/bin/mv \"$record.kept\" \"$record\"\n",
];

/// The judge's line for a release case whose entry holds no admissible digest behind the run.
fn no_end_digest() -> String {
    format!(
        "{RELEASE}: not credited: role owner uncredited by its evidence: {RELEASE_CASE} names a \
         mappings file that has another digest at the case's end than before it, or none\n"
    )
}

/// `released_on_the_record` asserts what a release's verdict rests on in `case`, a recorded case
/// of the release role as the judge then reads it: the digest of the record the lane read ahead
/// of the case, which is the literal [`RECORD_SHA256`], and the release's two events alone, one
/// of each name, each of the case and of that digest. A stand-in that printed no line, or another
/// record's digest, leaves an entry the judge refuses for that and not for its end digest.
fn released_on_the_record(case: &Object) {
    let Value::Object(mappings) = member(case, "mappings") else {
        panic!("the case records its mappings file: {case:?}")
    };
    assert_eq!(member(&mappings, "sha256"), text(RECORD_SHA256));
    let Value::Array(observed) = member(case, "observed") else {
        panic!("the case records its events: {case:?}")
    };
    let relayed: Vec<[Value; 3]> = observed
        .iter()
        .map(|event| match event {
            Value::Object(event) => ["name", "case", "detail"].map(|key| member(event, key)),
            other => panic!("an event is an object, not {other:?}"),
        })
        .collect();
    let printed = ["mappings-selected", "mappings-released"]
        .map(|name| [text(name), text(RELEASE_CASE), text(RECORD_SHA256)]);
    assert_eq!(relayed, printed, "the release's two events of the record");
}

/// `summary_rewritten` is the receipt text `recorded` with the value of its one `credited` line
/// set to `true` and of its one `first_failure` line set to null, as [`lines_rewritten`] sets a
/// line's value.
fn summary_rewritten(recorded: &str) -> String {
    let summary = [("\"credited\": ", "true"), ("\"first_failure\": ", "null")];
    lines_rewritten(recorded, &summary)
}

/// `lines_rewritten` is the receipt text `recorded` with, for each opening and value of `edits`,
/// the value of its one line that opens with that text set to that value: each line of the lane's
/// indented writing is replaced in place, so that every other byte of the text stands.
fn lines_rewritten(recorded: &str, edits: &[(&str, &str)]) -> String {
    let mut rewritten = recorded.to_owned();
    for (opening, value) in edits {
        let lines: Vec<&str> = recorded
            .lines()
            .filter(|line| line.trim_start().starts_with(opening))
            .collect();
        let [line] = lines[..] else {
            panic!("one line of the receipt opens with {opening}: {recorded}")
        };
        let indent = &line[..line.len() - line.trim_start().len()];
        let comma = if line.ends_with(',') { "," } else { "" };
        rewritten = rewritten.replacen(line, &format!("{indent}{opening}{value}{comma}"), 1);
    }
    rewritten
}

/// The stand-in releases the record the lane read and prints its two lines, and a file one byte
/// past the format's byte limit then stands at the record's path, so the lane's read behind the
/// case is refused: the lane turns the role down and names the file and the cause. The receipt
/// holds the release's two events of the recorded digest and a null digest behind the run, which
/// a release that succeeds leaves too, and the judge refuses it by the role's first failure. With
/// the receipt's two summary fields rewritten, `credited` to `true` and `first_failure` to null,
/// and no other byte of it changed, the judge still refuses it, by the pass's sentence on the
/// digest at the case's end: the entry says that the lane's read was refused. The control is the
/// same stand-in with no file behind its release, which the lane and the judge credit. A judge
/// that takes a release's null on the two events alone finds no reason in the rewritten receipt's
/// own values, and so does one beside a lane that records a refused read as a path with no
/// entry: each then refuses that receipt by another line, that of the role's `end` event, which
/// holds the status 1.
#[test]
fn a_release_the_lane_turned_down_behind_its_second_read_stays_refused_with_its_summary_rewritten()
{
    let past = super::past_the_limit();
    let credited = format!("{RELEASE}: credited on platform row {ROW}\n");
    let mut control = release_ending(RELEASES, "");
    let observer = control.observer();
    let ran = control.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let receipt = ran.receipt_path();
    let case = first_case(&ran.section());
    released_on_the_record(&case);
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    assert_eq!(member(&case, "mappings_unread"), text("absent"));
    assert_eq!(
        control.judge(RELEASE, &[&receipt]),
        (0, credited),
        "the control: no file stands behind the release"
    );
    let grown = format!("/usr/bin/truncate -s {past} \"$record\"\n");
    let mut state = release_ending(RELEASES, &grown);
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let turned_down = format!(
        "{RELEASE_CASE} ended with a mappings file at {} that is longer than 3276766 bytes",
        super::shown(&state.at("state/mappings"))
    );
    let section = ran.section();
    assert_eq!(failure(&section), turned_down);
    assert_eq!(member(&section, "credited"), Value::Bool(false));
    let receipt = ran.receipt_path();
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (
            1,
            format!("{RELEASE}: not credited: role owner uncredited: {turned_down}\n")
        ),
        "the receipt as the lane left it"
    );
    let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
    fs::write(&receipt, summary_rewritten(&recorded)).expect("the receipt is written");
    let section = ran.section();
    assert_eq!(member(&section, "credited"), Value::Bool(true));
    assert_eq!(member(&section, "first_failure"), Value::Null);
    released_on_the_record(&first_case(&section));
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, no_end_digest()),
        "the two summary fields are rewritten"
    );
    let case = first_case(&section);
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    assert_eq!(member(&case, "mappings_unread"), text("refused"));
}

/// The stand-in releases the record the lane read and prints its two lines, and a directory then
/// stands at the record's path. The lane's read behind the case finds an entry that is no regular
/// file: it gives no digest and is no refusal, so the lane credits the role by its own word. The
/// judge credits no such receipt: a read that failed is no release, and the entry says that the
/// read failed. A judge that takes a release's null on the two events alone credits it, and so
/// does one beside a reader that reports every read with no facts as a path with no entry.
#[test]
fn a_release_whose_path_holds_a_directory_behind_the_case_earns_no_credit() {
    let mut state = release_ending(RELEASES, "/usr/bin/mkdir \"$record\"\n");
    let observer = state.observer();
    let ran = state.lane(RELEASE, &["--observer", &observer]);
    let credited = format!("{RELEASE}/owner: credited on platform row {ROW}\n");
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, credited.as_str()),
        "{}",
        ran.err
    );
    assert!(
        state.at("state/mappings").is_dir(),
        "a directory stands at the record's path"
    );
    let receipt = ran.receipt_path();
    released_on_the_record(&first_case(&ran.section()));
    assert_eq!(
        state.judge(RELEASE, &[&receipt]),
        (1, no_end_digest()),
        "a directory stands where the release left no entry"
    );
    let case = first_case(&ran.section());
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    assert_eq!(member(&case, "mappings_unread"), text("failed"));
}

/// The lane's word that it read no digest behind a case and a digest behind that case contradict
/// each other. The stand-in releases the record the lane read and prints its two lines, and then a
/// directory, or a file one byte past the format's byte limit, stands at the record's path: the
/// lane records a null digest behind the run under `failed`, or under `refused` with the role
/// turned down. Each receipt then has its end digest set to the digest the lane recorded ahead of
/// the case, the second its two summary fields rewritten as well, and no other byte of either
/// changed; the log and the transcripts stand as the run left them, and they hold the release's
/// start, its two observations and its exit. The judge refuses both by the pass's sentence on
/// the digest at the case's end. A pass that takes the recorded digest without reading the word
/// beside it leaves no reason for either: the judge then credits the first and refuses the
/// second by another line, that of the role's `end` event, which holds the status 1.
#[test]
fn a_release_s_end_digest_set_to_the_recorded_one_beside_the_lane_s_word_earns_no_credit() {
    let past = super::past_the_limit();
    let recorded_digest = format!("\"{RECORD_SHA256}\"");
    let end_digest = ("\"mappings_after\": ", recorded_digest.as_str());
    let summary = [("\"credited\": ", "true"), ("\"first_failure\": ", "null")];
    let rows = [
        (
            "/usr/bin/mkdir \"$record\"\n".to_owned(),
            0,
            "failed",
            vec![end_digest],
        ),
        (
            format!("/usr/bin/truncate -s {past} \"$record\"\n"),
            1,
            "refused",
            vec![summary[0], summary[1], end_digest],
        ),
    ];
    let judged = rows.map(|(behind, code, word, edits)| {
        let mut state = release_ending(RELEASES, &behind);
        let observer = state.observer();
        let ran = state.lane(RELEASE, &["--observer", &observer]);
        assert_eq!(ran.code, code, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let recorded = fs::read_to_string(&receipt).expect("the receipt reads");
        fs::write(&receipt, lines_rewritten(&recorded, &edits)).expect("the receipt is written");
        let section = ran.section();
        assert_eq!(member(&section, "credited"), Value::Bool(true));
        assert_eq!(member(&section, "first_failure"), Value::Null);
        let case = first_case(&section);
        released_on_the_record(&case);
        assert_eq!(member(&case, "mappings_after"), text(RECORD_SHA256));
        assert_eq!(member(&case, "mappings_unread"), text(word));
        (word, state.judge(RELEASE, &[&receipt]))
    });
    let refused = |word| (word, (1, no_end_digest()));
    assert_eq!(
        judged,
        [refused("failed"), refused("refused")],
        "the end digest is the recorded one beside the lane's word"
    );
}
