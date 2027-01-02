use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt as _;

use super::*;
use crate::cli::Disposal;
use crate::state::Confirmation;

const INSTANCE: &str = "i-0123abcd";
const ELSEWHERE: &str = "i-0123abce";
const NO_FINDINGS: &str = r#"echo '{"findings":[],"release_blockers":[]}'"#;

struct Fixture {
    state: PathBuf,
    build: String,
    assigned: String,
    copy: String,
}

fn copy_text(build: &str) -> String {
    json!({
        "document": {
            "format": 1, "name": "sim", "profiles": ["a"], "counts": {}, "batch": 30,
            "wall": 600, "memory": 1 << 20, "processes": 64, "stint": 60,
        },
        "commit": {
            "format": 1, "commit": "a".repeat(40), "build": build,
            "campaign": "e".repeat(64),
        },
    })
    .to_string()
}

fn store_copy(state: &Path, digest: &str, text: &str) {
    let copies = state.join("assignments");
    crate::file::private_dir(&copies).expect("the copies' directory");
    std::fs::write(copies.join(format!("{digest}.json")), text).expect("a stored copy");
}

fn key(digit: char, instance: &str) -> String {
    format!("sim.{instance}.{}", digit.to_string().repeat(32))
}

fn root(digit: char, instance: &str, build: &str) -> Root {
    Root {
        name: "sim".into(),
        instance: instance.into(),
        nonce: digit.to_string().repeat(32),
        build: build.into(),
        counts: BTreeMap::new(),
        confirm_slots: 1,
        stints: 1,
        failures: 0,
        cpu_usec: 0,
        capacity_usec: 0,
        alarm: false,
        confirmation: Confirmation::Idle,
        pending: false,
        retry: None,
        deleting: false,
    }
}

impl Fixture {
    fn new(name: &str, body: &str) -> Self {
        let state = crate::file::scratch(name);
        let record = "the record of the build to retire";
        let build = crate::file::sha256(record.as_bytes());
        let started = state.join("started");
        // The `history` file lets tests vary the `findings` response
        // independently of the `dispose` response.
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\nif [ \"$1\" = findings ] && [ -f '{1}' ]; then cat \
             '{1}'; exit 0; fi\n{body}\n",
            started.display(),
            state.join("history").display()
        );
        let program = build::campaign(&state, &build);
        crate::file::private_dir(&build::archive(&state, &build)).expect("the build's directory");
        crate::file::script(&program, &script);
        crate::file::replace(
            &build::archive(&state, &build).join("build"),
            record.as_bytes(),
        )
        .expect("the build record");
        let recorded = json!({"format": 1, "commit": "c".repeat(40), "build": build,
                              "campaign": crate::file::sha256(script.as_bytes())});
        crate::file::replace(
            &build::record(&state, &build),
            recorded.to_string().as_bytes(),
        )
        .expect("the commit record");
        let assigned = crate::file::sha256(b"the record of the build the host moved to");
        let text = copy_text(&assigned);
        let copy = crate::file::sha256(text.as_bytes());
        store_copy(&state, &copy, &text);
        Self {
            state,
            build,
            assigned,
            copy,
        }
    }

    fn record(&self, assignment: Option<&str>, current: Option<&str>, roots: &[Root]) {
        let roots: BTreeMap<String, &Root> =
            roots.iter().map(|root| (root.campaign(), root)).collect();
        let recorded =
            json!({"format": 1, "assignment": assignment, "current": current, "roots": roots});
        crate::file::replace(
            &self.state.join("state.json"),
            recorded.to_string().as_bytes(),
        )
        .expect("state.json");
    }

    fn confirm_state(&self, campaign: &str) -> PathBuf {
        let dir = self
            .state
            .join("roots")
            .join(campaign)
            .join("confirm")
            .join("state");
        crate::file::private_dir(&dir).expect("the root's confirm state");
        dir
    }

    fn options(&self, disposal: Option<(&str, &str)>) -> Retire {
        Retire {
            state: self.state.clone(),
            build: self.build.clone(),
            disposal: disposal.map(|(root, finding)| Disposal {
                root: root.into(),
                finding: finding.into(),
                dispositions: 0,
            }),
        }
    }

    fn history(&self, finding: &str, dispositions: &Value) {
        let listing = json!({
            "findings": [{"id": finding, "resolved": false, "dispositions": dispositions}],
            "release_blockers": [],
        });
        std::fs::write(self.state.join("history"), listing.to_string()).expect("the history");
    }

    /// The default `history` lists the finding with zero dispositions, the
    /// count [`Fixture::options`] names.
    fn run(&self, disposal: Option<(&str, &str)>) -> (Result<u8, String>, String, String) {
        let history = self.state.join("history");
        let default = disposal.filter(|_| self.state.is_dir() && !history.exists());
        if let Some((_, finding)) = default {
            self.history(finding, &json!([]));
        }
        let options = self.options(disposal);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = retire(&options, INSTANCE, &mut out, &mut err);
        if default.is_some() {
            std::fs::remove_file(&history).expect("the history");
        }
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a text stream");
        (ended, text(out), text(err))
    }

    fn started(&self) -> Vec<String> {
        std::fs::read_to_string(self.state.join("started"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn remove(self) {
        std::fs::remove_dir_all(&self.state).expect("cleanup");
    }
}

fn listed_campaigns(out: &str) -> Vec<String> {
    let document: Value = serde_json::from_str(out).expect("the document parses");
    document["roots"]
        .as_array()
        .expect("the document's roots")
        .iter()
        .map(|row| row["campaign"].as_str().expect("a campaign").to_owned())
        .collect()
}

fn refused(fixture: &Fixture, campaign: &str, cause: &str, wrong: &str) {
    for disposal in [None, Some((campaign, "f1"))] {
        let (ended, out, err) = fixture.run(disposal);
        let refusal = ended.expect_err(wrong);
        assert!(refusal.contains(cause), "{wrong}: {refusal}");
        assert_eq!((out.as_str(), err.as_str()), ("", ""), "{wrong}");
    }
}

#[test]
fn the_dispose_call_writes_under_the_confirm_state_of_the_root_that_was_checked() {
    let fixture = Fixture::new("retire-args", NO_FINDINGS);
    let roots = [
        root('1', INSTANCE, &fixture.build),
        root('2', INSTANCE, &fixture.build),
    ];
    fixture.record(Some(&fixture.copy), None, &roots);
    let checked = moved(&fixture.state, &fixture.build, INSTANCE).expect("the checks pass");
    for digit in ['1', '2'] {
        let campaign = key(digit, INSTANCE);
        let confirm = fixture.confirm_state(&campaign);
        let expected: Vec<OsString> =
            include_str!("../../campaign-supervisor/testdata/retire-dispose.args")
                .lines()
                .map(|word| {
                    word.replace("{state}", &confirm.to_string_lossy())
                        .replace("{finding}", "f1")
                        .replace("{build}", &fixture.assigned)
                        .into()
                })
                .collect();
        assert_eq!(
            checked.dispose_args(&campaign, "f1"),
            Ok(expected),
            "a call for {campaign} with another --state would resolve a finding under a root \
             that was not the one checked"
        );
    }
    let unrecorded = key('3', INSTANCE);
    let refusal = checked
        .dispose_args(&unrecorded, "f1")
        .expect_err("a root that state.json does not record");
    assert!(
        refusal.contains("records no root") && refusal.contains(&unrecorded),
        "the refusal names the unrecorded root: {refusal}"
    );
    let (ended, out, _) = fixture.run(Some((&unrecorded, "f1")));
    assert_eq!(
        (ended, out.as_str()),
        (Err(refusal), ""),
        "a write for an unrecorded root would compose a path from the caller's text alone"
    );
    assert_eq!(
        fixture.started(),
        Vec::<String>::new(),
        "no child starts for an unrecorded root"
    );
    fixture.remove();
}

#[test]
fn a_root_of_another_instance_is_neither_listed_nor_disposed() {
    let fixture = Fixture::new("retire-instance", NO_FINDINGS);
    let roots = [
        root('a', ELSEWHERE, &fixture.build),
        root('b', INSTANCE, &fixture.build),
    ];
    fixture.record(Some(&fixture.copy), None, &roots);
    let foreign = key('a', ELSEWHERE);
    fixture.confirm_state(&foreign);
    let (ended, out, _) = fixture.run(None);
    assert_eq!(ended, Ok(0));
    let document: Value = serde_json::from_str(&out).expect("the document parses");
    assert_eq!(
        document["roots"],
        json!([{"campaign": key('b', INSTANCE), "confirmation": "idle", "pending": false,
                "listing": {"findings": [], "release_blockers": []}}]),
        "a listing that names the root of {ELSEWHERE} would offer a root this instance did \
         not create, and a root with no confirm state and no confirmed line holds no finding"
    );
    assert_eq!(
        fixture.started(),
        Vec::<String>::new(),
        "a root with no confirm state starts no findings child"
    );
    let (ended, out, _) = fixture.run(Some((&foreign, "f1")));
    let refusal = ended.expect_err("a root recorded under another instance id");
    assert!(
        refusal.contains("instance") && refusal.contains(ELSEWHERE),
        "the refusal names the other instance: {refusal}"
    );
    assert_eq!(out, "");
    assert_eq!(
        fixture.started(),
        Vec::<String>::new(),
        "a child for the root of {ELSEWHERE} would read or write another instance's findings"
    );
    fixture.remove();
}

fn shared(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("the mode");
}

#[test]
fn a_build_that_fails_its_record_check_is_refused_in_both_forms_and_starts_no_child() {
    type Damage = fn(&Fixture);
    let damages: [(&str, Damage, &str); 9] = [
        (
            "build-absent",
            |fixture| {
                std::fs::remove_dir_all(build::dir(&fixture.state, &fixture.build))
                    .expect("the build's directory is removed");
            },
            "is not on disk",
        ),
        (
            "binary",
            |fixture| {
                let program = build::campaign(&fixture.state, &fixture.build);
                let mut script = std::fs::read(&program).expect("the stand-in campaign");
                script.extend_from_slice(b"echo changed\n");
                std::fs::write(&program, script).expect("a changed binary");
            },
            "campaign binary",
        ),
        (
            "archive",
            |fixture| {
                let record = build::archive(&fixture.state, &fixture.build).join("build");
                std::fs::write(record, "the record of another build").expect("a changed record");
            },
            "is not build",
        ),
        (
            "record-damaged",
            |fixture| {
                std::fs::write(build::record(&fixture.state, &fixture.build), "{")
                    .expect("a damaged commit record");
            },
            "record.json",
        ),
        (
            "record-absent",
            |fixture| {
                std::fs::remove_file(build::record(&fixture.state, &fixture.build))
                    .expect("the commit record is removed");
            },
            "is not on disk",
        ),
        (
            "record-other",
            |fixture| {
                let other = json!({"format": 1, "commit": "c".repeat(40),
                                   "build": fixture.assigned, "campaign": "e".repeat(64)});
                std::fs::write(
                    build::record(&fixture.state, &fixture.build),
                    other.to_string(),
                )
                .expect("the commit record of another build");
            },
            "names build",
        ),
        (
            "binary-shared",
            |fixture| shared(&build::campaign(&fixture.state, &fixture.build), 0o775),
            "campaign is writable by its group or other users",
        ),
        (
            "archive-shared",
            |fixture| {
                shared(
                    &build::archive(&fixture.state, &fixture.build).join("build"),
                    0o602,
                );
            },
            "archive/build is writable by its group or other users",
        ),
        (
            "record-shared",
            |fixture| shared(&build::record(&fixture.state, &fixture.build), 0o620),
            "record.json is writable by its group or other users",
        ),
    ];
    for (name, damage, cause) in damages {
        let fixture = Fixture::new(&format!("retire-build-{name}"), NO_FINDINGS);
        let campaign = key('1', INSTANCE);
        fixture.record(
            Some(&fixture.copy),
            None,
            &[root('1', INSTANCE, &fixture.build)],
        );
        fixture.confirm_state(&campaign);
        damage(&fixture);
        refused(
            &fixture,
            &campaign,
            cause,
            &format!("{name}: a build that fails its check is used"),
        );
        assert_eq!(
            fixture.started(),
            Vec::<String>::new(),
            "{name}: a child of this build would run a binary its record does not name"
        );
        fixture.remove();
    }
}

#[test]
fn a_copy_whose_build_is_no_sha256_is_refused() {
    let fixture = Fixture::new("retire-copy-build", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.confirm_state(&campaign);
    let digest = "d".repeat(64);
    for named in [
        String::new(),
        "latest".to_owned(),
        "d".repeat(63),
        "D".repeat(64),
        format!("{digest}\nlatest"),
        format!("latest\n{digest}"),
        format!("{digest}\n"),
    ] {
        let text = copy_text(&named);
        let copy = crate::file::sha256(text.as_bytes());
        store_copy(&fixture.state, &copy, &text);
        fixture.record(Some(&copy), None, &[root('1', INSTANCE, &fixture.build)]);
        refused(
            &fixture,
            &campaign,
            "no SHA-256",
            &format!("the copy's build {named:?} is taken for a build other than the retired one"),
        );
    }
    assert_eq!(
        fixture.started(),
        Vec::<String>::new(),
        "a child behind such a copy would write evidence that names no build"
    );
    fixture.remove();
}

#[test]
fn a_copy_that_does_not_parse_or_is_missing_is_refused() {
    let fixture = Fixture::new("retire-copy-read", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.confirm_state(&campaign);
    let damaged = r#"{"document":"#;
    let unparsed = crate::file::sha256(damaged.as_bytes());
    store_copy(&fixture.state, &unparsed, damaged);
    let missing = crate::file::sha256(b"a copy that is not stored");
    let absent = fixture
        .state
        .join("assignments")
        .join(format!("{missing}.json"));
    for (copy, cause) in [
        (unparsed, "the stored assignment".to_owned()),
        (missing, format!("{} is missing", absent.display())),
    ] {
        fixture.record(Some(&copy), None, &[root('1', INSTANCE, &fixture.build)]);
        refused(
            &fixture,
            &campaign,
            &cause,
            "the call goes on without the build that the copy in force names",
        );
    }
    std::fs::remove_dir_all(fixture.state.join("assignments")).expect("the copies leave");
    refused(
        &fixture,
        &campaign,
        &format!("{} is missing", absent.display()),
        "a state with no directory of copies is refused in other words than a missing copy",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn a_state_without_its_current_member_is_refused_and_a_null_current_lists_the_builds_roots() {
    let fixture = Fixture::new("retire-current", NO_FINDINGS);
    let roots = [
        root('1', INSTANCE, &fixture.build),
        root('2', INSTANCE, &fixture.build),
    ];
    fixture.record(Some(&fixture.copy), None, &roots);
    let (ended, out, _) = fixture.run(None);
    assert_eq!(ended, Ok(0));
    assert_eq!(
        listed_campaigns(&out),
        [key('1', INSTANCE), key('2', INSTANCE)],
        "a null current names no current root, so a listing without both roots hides one"
    );
    let path = fixture.state.join("state.json");
    let mut recorded: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("state.json")).expect("it parses");
    let members = recorded.as_object_mut().expect("a state");
    assert_eq!(members.remove("current"), Some(Value::Null));
    std::fs::write(&path, recorded.to_string()).expect("a state without current");
    refused(
        &fixture,
        &key('1', INSTANCE),
        "missing field `current`",
        "an absent current is read as null, so the current root passes for an old one",
    );
    fixture.remove();
}

#[test]
fn a_copy_whose_bytes_differ_from_its_digest_is_refused() {
    let fixture = Fixture::new("retire-copy-digest", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.confirm_state(&campaign);
    let named = crate::file::sha256(b"the bytes that state.json recorded");
    store_copy(&fixture.state, &named, &copy_text(&fixture.assigned));
    fixture.record(Some(&named), None, &[root('1', INSTANCE, &fixture.build)]);
    refused(
        &fixture,
        &campaign,
        "differs from its recorded digest",
        "a copy with other bytes than state.json recorded is taken for the copy in force",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn a_failed_listing_names_its_root_lists_the_other_root_and_exits_1() {
    let held = "1".repeat(32);
    let line = "campaign findings: a record is held";
    let listing = r#"{"findings":[{"id":"f1","resolved":false}],"release_blockers":[]}"#;
    let body =
        format!("case \"$3\" in *{held}*) echo '{line}' >&2; exit 4;; esac\necho '{listing}'");
    let fixture = Fixture::new("retire-listing", &body);
    let mut failing = root('1', INSTANCE, &fixture.build);
    failing.confirmation = Confirmation::Held("a hold".into());
    failing.pending = true;
    let roots = [failing, root('2', INSTANCE, &fixture.build)];
    fixture.record(Some(&fixture.copy), None, &roots);
    let states = ['1', '2'].map(|digit| fixture.confirm_state(&key(digit, INSTANCE)));
    let (ended, out, err) = fixture.run(None);
    assert_eq!(
        ended,
        Ok(1),
        "an exit 0 would report a root as listed whose findings were not read"
    );
    let document: Value = serde_json::from_str(&out).expect("the document parses");
    let expected = json!({
        "build": fixture.build,
        "assigned": fixture.assigned,
        "instance": INSTANCE,
        "roots": [
            {"campaign": key('1', INSTANCE), "confirmation": "held", "pending": true,
             "error": format!("campaign findings exited 4: {line}")},
            {"campaign": key('2', INSTANCE), "confirmation": "idle", "pending": false,
             "listing": {"findings": [{"id": "f1", "resolved": false}],
                         "release_blockers": []}},
        ],
    });
    assert_eq!(
        document, expected,
        "a failed listing that ends the command, or an empty listing in its place, hides the \
         other root or the failure"
    );
    assert_eq!(err, "");
    let calls: Vec<String> = states
        .iter()
        .map(|state| format!("findings --state {}", state.display()))
        .collect();
    assert_eq!(
        fixture.started(),
        calls,
        "each root is listed once, under its own confirm state"
    );
    fixture.remove();
}

#[test]
fn a_copy_that_names_the_build_or_a_state_without_a_copy_is_refused() {
    let fixture = Fixture::new("retire-unmoved", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.confirm_state(&campaign);
    let roots = [root('1', INSTANCE, &fixture.build)];
    let text = copy_text(&fixture.build);
    let unmoved = crate::file::sha256(text.as_bytes());
    store_copy(&fixture.state, &unmoved, &text);
    fixture.record(Some(&unmoved), None, &roots);
    refused(
        &fixture,
        &campaign,
        &format!(
            "the copy in force names build {}: the host has not moved to another build",
            fixture.build
        ),
        "roots of the build the runner still sweeps are retired",
    );
    fixture.record(None, None, &roots);
    refused(
        &fixture,
        &campaign,
        "state.json names no copy in force",
        "a state without a copy passes for a host that moved to another build",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn the_current_root_a_deleting_root_and_a_root_of_another_build_are_refused_and_unlisted() {
    let fixture = Fixture::new("retire-roots", NO_FINDINGS);
    let mut deleting = root('2', INSTANCE, &fixture.build);
    deleting.deleting = true;
    let third = crate::file::sha256(b"the record of a third build");
    let roots = [
        root('1', INSTANCE, &fixture.build),
        deleting,
        root('3', INSTANCE, &third),
        root('4', INSTANCE, &fixture.build),
    ];
    let current = key('1', INSTANCE);
    fixture.record(Some(&fixture.copy), Some(&current), &roots);
    let states = ['1', '2', '3', '4'].map(|digit| fixture.confirm_state(&key(digit, INSTANCE)));
    let (ended, out, _) = fixture.run(None);
    assert_eq!(ended, Ok(0));
    assert_eq!(
        listed_campaigns(&out),
        [key('4', INSTANCE)],
        "a listing with the current root, a deleting root or a root of another build offers a \
         root that the runner sweeps or removes, or that another build's binary reads"
    );
    let listed = [format!("findings --state {}", states[3].display())];
    assert_eq!(fixture.started(), listed);
    for (digit, cause) in [
        ('1', "is the current root".to_owned()),
        ('2', "is marked deleting".to_owned()),
        ('3', format!("is of build {third}")),
    ] {
        let campaign = key(digit, INSTANCE);
        let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
        let refusal = ended.expect_err("a root the listing leaves out is written to");
        assert!(
            refusal.contains(&campaign) && refusal.contains(&cause),
            "the refusal names the root and the cause {cause:?}: {refusal}"
        );
        assert_eq!((out.as_str(), err.as_str()), ("", ""));
    }
    assert_eq!(
        fixture.started(),
        listed,
        "a dispose for a refused root would write under a root the listing left out"
    );
    fixture.remove();
}

#[test]
fn each_end_of_dispose_gives_its_exit_and_both_streams_are_passed_on() {
    let printed = "echo 'the disposition'; echo 'a line of dispose' >&2";
    for (name, end, code, cause) in [
        ("0", "exit 0", 0, None),
        ("2", "exit 2", 12, None),
        ("3", "exit 3", 13, None),
        ("4", "exit 4", 14, None),
        ("7", "exit 7", 10, Some("code 7,")),
        ("signal", "kill -KILL $$", 10, Some("code 137,")),
    ] {
        let fixture = Fixture::new(&format!("retire-exit-{name}"), &format!("{printed}\n{end}"));
        let campaign = key('1', INSTANCE);
        fixture.record(
            Some(&fixture.copy),
            None,
            &[root('1', INSTANCE, &fixture.build)],
        );
        let confirm = fixture.confirm_state(&campaign);
        let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
        assert_eq!(
            ended,
            Ok(code),
            "{end}: another exit would report another outcome of the write"
        );
        assert_eq!(
            out, "the disposition\n",
            "{end}: the child's standard output is passed on unchanged"
        );
        let own = err
            .strip_prefix("a line of dispose\n")
            .unwrap_or_else(|| panic!("{end}: the child's standard error comes first: {err}"));
        match cause {
            None => assert_eq!(own, "", "{end}: an exit of the table adds no line"),
            Some(cause) => assert!(
                own.starts_with("sim-host retire: campaign dispose ended with ")
                    && own.contains(cause)
                    && own.ends_with("the outcome of the write is unknown\n")
                    && own.lines().count() == 1,
                "{end}: one line names the cause and the unknown outcome: {own}"
            ),
        }
        let call = format!(
            "dispose --state {} --finding f1 --disposition resolved --evidence the assignment \
             moved to build {}",
            confirm.display(),
            fixture.assigned
        );
        let listing = format!("findings --state {}", confirm.display());
        assert_eq!(
            fixture.started(),
            [listing, call],
            "{end}: dispose starts once, behind one listing"
        );
        fixture.remove();
    }
}

#[test]
fn a_history_that_differs_from_the_count_of_the_call_exits_15_and_starts_no_dispose() {
    let fixture = Fixture::new("retire-history", "echo 'the disposition'");
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    let confirm = fixture.confirm_state(&campaign);
    let listing = format!("findings --state {}", confirm.display());
    let blocker = json!({"number": 1, "decision": "release-blocker"});
    let resolved = json!({"number": 2, "decision": "resolved"});
    let mut listings = Vec::new();
    // The call names zero dispositions. The first history models a blocker
    // recorded after the operator's listing, the second a `resolved` that
    // an earlier call appended behind it.
    for (grown, held) in [(json!([blocker]), 1), (json!([blocker, resolved]), 2)] {
        fixture.history("f1", &grown);
        let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
        listings.push(listing.clone());
        assert_eq!(
            ended,
            Ok(EXIT_HISTORY),
            "a resolved behind {held} entries the call does not name clears a decision nobody \
             read"
        );
        assert_eq!(out, "");
        assert_eq!(
            err,
            format!(
                "sim-host retire: finding f1 of root {campaign} holds {held} dispositions and \
                 the call names 0; no disposition was written\n"
            )
        );
        assert_eq!(fixture.started(), listings, "dispose started");
    }
    for (listed, cause) in [
        (
            json!({"findings": [], "release_blockers": []}),
            "holds no one row of finding f1",
        ),
        (
            json!({"findings": [{"id": "f2", "dispositions": []}], "release_blockers": []}),
            "holds no one row of finding f1",
        ),
        (
            json!({"findings": [{"id": "f1", "dispositions": []},
                                {"id": "f1", "dispositions": []}],
                   "release_blockers": []}),
            "holds no one row of finding f1",
        ),
        (
            json!({"findings": [{"id": "f1", "resolved": false}], "release_blockers": []}),
            "holds no dispositions of finding f1",
        ),
        (
            json!({"findings": [{"id": "f1", "dispositions": 0}], "release_blockers": []}),
            "holds no dispositions of finding f1",
        ),
        (
            json!({"findings": [{"id": "f1", "dispositions": []}]}),
            "printed no findings and release_blockers arrays",
        ),
    ] {
        std::fs::write(fixture.state.join("history"), listed.to_string()).expect("the listing");
        let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
        listings.push(listing.clone());
        let refusal = ended.expect_err("a listing that shows no history of the finding");
        assert!(refusal.ends_with(cause), "{listed}: {refusal}");
        assert_eq!((out.as_str(), err.as_str()), ("", ""), "{listed}");
        assert_eq!(fixture.started(), listings, "{listed}: dispose started");
    }
    let beside = json!({
        "findings": [{"id": "f2", "resolved": true, "dispositions": [blocker, resolved]},
                     {"id": "f1", "resolved": false, "dispositions": []}],
        "release_blockers": [],
    });
    std::fs::write(fixture.state.join("history"), beside.to_string()).expect("the listing");
    let (ended, out, _) = fixture.run(Some((&campaign, "f1")));
    assert_eq!(
        (ended, out.as_str()),
        (Ok(0), "the disposition\n"),
        "the history the call names, behind the row of another finding"
    );
    assert_eq!(fixture.started().len(), listings.len() + 2);
    fixture.history("f1", &json!([blocker]));
    let named = |count: u64| {
        let mut options = fixture.options(Some((&campaign, "f1")));
        options
            .disposal
            .as_mut()
            .expect("the second form")
            .dispositions = count;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ended = retire(&options, INSTANCE, &mut out, &mut err);
        (ended, String::from_utf8(out).expect("a text stream"))
    };
    assert_eq!(
        named(2),
        (Ok(EXIT_HISTORY), String::new()),
        "a call that names more entries than the finding holds"
    );
    assert_eq!(
        named(1),
        (Ok(0), "the disposition\n".to_owned()),
        "a call that names the one entry the finding holds"
    );
    fixture.remove();
}

struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from_raw_os_error(libc::ENOSPC))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_dispose_whose_output_cannot_be_passed_on_keeps_its_exit_and_names_the_stream() {
    let fixture = Fixture::new("retire-unpassed", "echo 'the disposition'");
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    fixture.confirm_state(&campaign);
    fixture.history("f1", &json!([]));
    let options = fixture.options(Some((&campaign, "f1")));
    let mut err = Vec::new();
    let ended = retire(&options, INSTANCE, &mut Full, &mut err);
    assert_eq!(
        ended,
        Ok(0),
        "dispose exited 0, so another exit would report another outcome of the write"
    );
    let err = String::from_utf8(err).expect("a text stream");
    assert!(
        err.starts_with("sim-host retire: the output of campaign dispose was not passed on: ")
            && err.lines().count() == 1,
        "one line says that the disposition dispose printed was not passed on: {err}"
    );
    assert_eq!(
        fixture.started().len(),
        2,
        "dispose starts once, behind one listing"
    );
    fixture.remove();
}

#[test]
fn a_dispose_whose_descendant_holds_its_output_exits_10_after_five_seconds() {
    let fixture = Fixture::new("retire-held-pipe", "sleep 60 &\necho 'the disposition'");
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    fixture.confirm_state(&campaign);
    let began = std::time::Instant::now();
    let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
    let waited = began.elapsed();
    assert_eq!(
        ended,
        Ok(10),
        "a dispose whose output did not end leaves the outcome of its write unknown"
    );
    assert_eq!(out, "", "nothing dispose wrote is printed");
    assert_eq!(
        err,
        "sim-host retire: campaign dispose left a process holding its output; the outcome of \
         the write is unknown\n"
    );
    assert!(
        (Duration::from_secs(5)..Duration::from_secs(30)).contains(&waited),
        "the pipes get 5 seconds behind the exit, and the descendant's 60 are not waited: \
         {waited:?}"
    );
    fixture.remove();
}

#[test]
fn a_dispose_that_cannot_start_exits_10_and_names_the_failed_start() {
    let fixture = Fixture::new("retire-no-start", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    let confirm = fixture.confirm_state(&campaign);
    let program = build::campaign(&fixture.state, &fixture.build);
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o644))
        .expect("no execute bit");
    let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
    let refusal = ended.expect_err("a listing that cannot start");
    assert!(
        refusal.starts_with("campaign findings did not start: "),
        "{refusal}"
    );
    assert_eq!((out.as_str(), err.as_str()), ("", ""));
    let checked = moved(&fixture.state, &fixture.build, INSTANCE).expect("the checks pass");
    let args = checked.dispose_args(&campaign, "f1").expect("the call");
    assert!(confirm.is_dir());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = disposed(&program, &args, &mut out, &mut err);
    let err = String::from_utf8(err).expect("a text stream");
    assert_eq!(
        ended, 10,
        "a refusal with exit 2 would say that the build's files failed their check"
    );
    assert_eq!(out, b"");
    assert!(
        err.starts_with("sim-host retire: campaign dispose did not start: ")
            && err.ends_with("; the outcome of the write is unknown\n")
            && err.lines().count() == 1,
        "one line names the failed start: {err}"
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn a_root_whose_confirmed_lines_have_no_confirm_state_is_named_with_the_count() {
    let fixture = Fixture::new("retire-count", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    let confirm = fixture.state.join("roots").join(&campaign).join("confirm");
    crate::file::private_dir(&confirm).expect("the root's confirm directory");
    crate::file::replace(&confirm.join("confirmed"), b"2").expect("a count of two lines");
    let (ended, out, _) = fixture.run(None);
    assert_eq!(
        ended,
        Ok(1),
        "an exit 0 would report a root as holding no finding whose confirm state is lost"
    );
    let document: Value = serde_json::from_str(&out).expect("the document parses");
    let error = format!(
        "{} is missing and confirm counts 2 lines",
        confirm.join("state").display()
    );
    assert_eq!(
        document["roots"],
        json!([{"campaign": campaign, "confirmation": "idle", "pending": false,
                "error": error}]),
        "a count read as 0 would give the root the listing of no finding"
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn the_listings_of_one_call_stay_under_one_total_and_a_root_past_it_names_both_figures() {
    let fixture = Fixture::new("retire-total", NO_FINDINGS);
    let roots = ['1', '2', '3'].map(|digit| root(digit, INSTANCE, &fixture.build));
    fixture.record(Some(&fixture.copy), None, &roots);
    let states = ['1', '2', '3'].map(|digit| fixture.confirm_state(&key(digit, INSTANCE)));
    // The stand-in prints 38 bytes for each root.
    let one = 38;
    let checked = moved(&fixture.state, &fixture.build, INSTANCE).expect("the checks pass");
    let (document, complete) = listed(&checked, 3 * one);
    assert!(complete, "three listings at their total");
    assert_eq!(document["roots"].as_array().map(Vec::len), Some(3));
    std::fs::remove_file(fixture.state.join("started")).expect("the log");
    let (document, complete) = listed(&checked, one + one - 1);
    assert!(
        !complete,
        "a document that left two roots out reads as complete"
    );
    let program = build::campaign(&fixture.state, &fixture.build);
    // Where a shell reads each character of both paths as itself, they stand in the advice with no quotes.
    let plain = |path: &Path| {
        path.to_str()
            .expect("a text path")
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-".contains(&byte))
    };
    let past = |phrase: &str, state: &Path| {
        format!(
            "the listings of this call hold 76 bytes {phrase}, past their total of 75: list \
             this root by itself with {} findings --state {}",
            program.display(),
            state.display()
        )
    };
    let rows = document["roots"].as_array().expect("the rows");
    assert_eq!(rows.len(), 3, "every root keeps its row");
    assert!(rows[0]["listing"].is_object() && rows[0]["error"].is_null());
    for ((row, phrase), state) in rows[1..]
        .iter()
        .zip(["with this root's", "ahead of this root"])
        .zip(&states[1..])
    {
        let (figures, command) = advised(&row["error"]);
        assert_eq!(
            figures,
            format!(
                "the listings of this call hold 76 bytes {phrase}, past their total of 75: list \
                 this root"
            )
        );
        assert_eq!(command, listing_of(&program, state));
        if plain(&program) && plain(state) {
            assert_eq!(row["error"], past(phrase, state));
        }
        assert!(row["listing"].is_null(), "a listing kept past the total");
    }
    assert_eq!(
        fixture.started(),
        states[..2]
            .iter()
            .map(|state| format!("findings --state {}", state.display()))
            .collect::<Vec<_>>(),
        "a child started for a root behind the one that passed the total"
    );
    fixture.remove();
}

/// The words that a shell reads in `words`, which are given to `set` and not run. A NUL stands between
/// two of them, so a word that holds a line end is one word.
fn shell_words(words: &str) -> Vec<String> {
    let shell = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("set -- {words}; printf '%s\\0' \"$@\"")])
        .output()
        .expect("a shell");
    assert!(shell.status.success(), "{words}: {shell:?}");
    let words = String::from_utf8(shell.stdout).expect("text");
    words.split_terminator('\0').map(str::to_owned).collect()
}

/// The error of a row past the total: its figures, and the words of the command that it advises.
fn advised(error: &Value) -> (&str, Vec<String>) {
    let error = error.as_str().expect("an error");
    let (figures, command) = error
        .split_once(" by itself with ")
        .expect("an advised command");
    (figures, shell_words(command))
}

/// The words of the command by which `program` lists the root of the confirm state `state`.
fn listing_of(program: &Path, state: &Path) -> [String; 4] {
    let text = |path: &Path| path.to_str().expect("a text path").to_owned();
    [
        text(program),
        "findings".into(),
        "--state".into(),
        text(state),
    ]
}

/// The command that a row past the total advises gives a shell the program and the state directory as
/// one word each. The state directory here holds spaces and a word that a shell expands. Three paths are
/// held beside it: one that needs no quotes and comes back as it stands, one with a quote and a line end
/// of its own, and a relative program path that opens like an assignment, which a shell has to run and
/// not assign.
#[test]
fn the_command_that_lists_one_root_keeps_each_path_one_word_for_a_shell() {
    let fixture = Fixture::new("retire $HOME files", NO_FINDINGS);
    let roots = ['1', '2'].map(|digit| root(digit, INSTANCE, &fixture.build));
    fixture.record(Some(&fixture.copy), None, &roots);
    let states = ['1', '2'].map(|digit| fixture.confirm_state(&key(digit, INSTANCE)));
    let checked = moved(&fixture.state, &fixture.build, INSTANCE).expect("the checks pass");
    // The stand-in prints 38 bytes for each root.
    let (document, _) = listed(&checked, 75);
    let program = build::campaign(&fixture.state, &fixture.build);
    assert_eq!(
        advised(&document["roots"][1]["error"]).1,
        listing_of(&program, &states[1])
    );
    let plain = "/data/sim-host/builds/0a/campaign";
    assert_eq!(word(Path::new(plain)), plain);
    let quoted = "/data/it's here/*\nand there";
    assert_eq!(shell_words(&word(Path::new(quoted))), [quoted]);
    std::fs::create_dir(fixture.state.join("data=one")).expect("a directory");
    std::os::unix::fs::symlink("/bin/echo", fixture.state.join("data=one/tool"))
        .expect("a program");
    let ran = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("{} ran", word(Path::new("data=one/tool")))])
        .current_dir(&fixture.state)
        .output()
        .expect("a shell");
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "ran\n", "{ran:?}");
    fixture.remove();
}

#[test]
fn a_listing_that_is_rejected_for_its_shape_takes_no_bytes_of_the_total() {
    let bare = "1".repeat(32);
    let body = format!("case \"$3\" in *{bare}*) echo '{{}}';; *) {NO_FINDINGS};; esac");
    let fixture = Fixture::new("retire-total-shape", &body);
    let roots = ['1', '2'].map(|digit| root(digit, INSTANCE, &fixture.build));
    fixture.record(Some(&fixture.copy), None, &roots);
    for digit in ['1', '2'] {
        fixture.confirm_state(&key(digit, INSTANCE));
    }
    let checked = moved(&fixture.state, &fixture.build, INSTANCE).expect("the checks pass");
    // The stand-in prints 38 bytes for the second root, the whole total.
    let (document, complete) = listed(&checked, 38);
    assert!(!complete, "the first root's listing lacks its arrays");
    let rows = document["roots"].as_array().expect("the rows");
    assert_eq!(
        rows[0]["error"],
        json!("campaign findings printed no findings and release_blockers arrays")
    );
    assert!(
        rows[1]["listing"].is_object() && rows[1]["error"].is_null(),
        "the bytes of a listing that the document leaves out count toward its total: {}",
        rows[1]
    );
    fixture.remove();
}

#[test]
fn a_listing_without_its_two_arrays_is_an_error_of_its_root() {
    let (bare, null, lone) = ("1".repeat(32), "2".repeat(32), "3".repeat(32));
    let typed = "5".repeat(32);
    let listing = r#"{"findings":[{"id":"f1","resolved":true,"blocker":false,"dispositions":[{"number":1,"decision":"release-blocker","evidence":"held"},{"number":2,"decision":"resolved","evidence":"moved"}]}],"release_blockers":[]}"#;
    let body = format!(
        "case \"$3\" in *{bare}*) echo '{{}}';; \
         *{null}*) echo '{{\"findings\":null,\"release_blockers\":[]}}';; \
         *{lone}*) echo '{{\"findings\":[]}}';; \
         *{typed}*) echo '{{\"findings\":[],\"release_blockers\":{{}}}}';; \
         *) echo '{listing}';; esac"
    );
    let fixture = Fixture::new("retire-shape", &body);
    let roots = ['1', '2', '3', '4', '5'].map(|digit| root(digit, INSTANCE, &fixture.build));
    fixture.record(Some(&fixture.copy), None, &roots);
    for digit in ['1', '2', '3', '4', '5'] {
        fixture.confirm_state(&key(digit, INSTANCE));
    }
    let (ended, out, _) = fixture.run(None);
    assert_eq!(
        ended,
        Ok(1),
        "an exit 0 would pass a document without findings for a listing of no finding"
    );
    let document: Value = serde_json::from_str(&out).expect("the document parses");
    let error = "campaign findings printed no findings and release_blockers arrays";
    let row = |digit: char| json!({"campaign": key(digit, INSTANCE), "confirmation": "idle", "pending": false});
    let (mut first, mut second, mut third, mut fourth) = (row('1'), row('2'), row('3'), row('4'));
    let mut fifth = row('5');
    first["error"] = json!(error);
    second["error"] = json!(error);
    third["error"] = json!(error);
    fourth["listing"] = serde_json::from_str(listing).expect("the valid listing");
    fifth["error"] = json!(error);
    assert_eq!(
        document["roots"],
        json!([first, second, third, fourth, fifth]),
        "a listing that holds its findings and lacks its release blockers, or holds them as \
         another type, is no listing, and a listing with both arrays is printed with each \
         finding's numbered dispositions"
    );
    fixture.remove();
}

#[test]
fn a_state_directory_that_others_can_write_is_refused_and_starts_no_child() {
    let fixture = Fixture::new("retire-shared", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    fixture.confirm_state(&campaign);
    let (ended, _, _) = fixture.run(None);
    assert_eq!(ended, Ok(0), "the fixture passes every other check");
    let listed = fixture.started();
    let absent = Fixture {
        state: fixture.state.join("absent"),
        build: fixture.build.clone(),
        assigned: fixture.assigned.clone(),
        copy: fixture.copy.clone(),
    };
    refused(
        &absent,
        &campaign,
        &absent.state.display().to_string(),
        "a state directory that does not exist passes the private-directory check",
    );
    assert!(
        !crate::file::exists(&absent.state).expect("the path is read"),
        "a check that creates the state directory would leave one behind a mistyped path"
    );
    let own = fixture.state.display();
    let named = format!("{own}: {own} is writable by its group or other users");
    for mode in [0o770, 0o1770] {
        std::fs::set_permissions(&fixture.state, std::fs::Permissions::from_mode(mode))
            .expect("a group-writable state directory");
        for disposal in [None, Some((campaign.as_str(), "f1"))] {
            let (ended, _, _) = fixture.run(disposal);
            assert_eq!(
                ended,
                Err(named.clone()),
                "mode {mode:o}, {disposal:?}: a binary under a state directory that another \
                 user can write is started, or the refusal names another directory"
            );
        }
    }
    assert_eq!(
        fixture.started(),
        listed,
        "no child starts from the shared directory"
    );
    std::fs::set_permissions(&fixture.state, std::fs::Permissions::from_mode(0o700))
        .expect("the directory is the user's alone again");
    fixture.remove();
}

#[test]
fn a_directory_of_the_state_that_its_group_can_write_is_refused_and_starts_no_child() {
    type Named = fn(&Fixture) -> PathBuf;
    let rows: [(&str, Named); 4] = [
        ("builds", |fixture| build::builds(&fixture.state)),
        ("build", |fixture| {
            build::dir(&fixture.state, &fixture.build)
        }),
        ("assignments", |fixture| state::assignments(&fixture.state)),
        ("roots", |fixture| state::roots(&fixture.state)),
    ];
    let mut used = Vec::new();
    for (name, named) in rows {
        let fixture = Fixture::new(&format!("retire-shared-{name}"), NO_FINDINGS);
        let campaign = key('1', INSTANCE);
        fixture.record(
            Some(&fixture.copy),
            None,
            &[root('1', INSTANCE, &fixture.build)],
        );
        fixture.confirm_state(&campaign);
        let (ended, _, _) = fixture.run(None);
        assert_eq!(ended, Ok(0), "{name}: the fixture passes every check");
        let listed = fixture.started();
        let shared = named(&fixture);
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o770))
            .expect("a group-writable directory");
        let cause = format!(
            "{} is writable by its group or other users",
            shared.display()
        );
        for disposal in [None, Some((campaign.as_str(), "f1"))] {
            let (ended, out, err) = fixture.run(disposal);
            let refused = matches!(&ended, Err(refusal) if refusal.contains(&cause));
            if !(refused && out.is_empty() && err.is_empty()) {
                used.push(format!("{name}, {disposal:?}: {ended:?}"));
            }
        }
        if fixture.started() != listed {
            used.push(format!("{name}: a child started"));
        }
        fixture.remove();
    }
    assert_eq!(
        used,
        Vec::<String>::new(),
        "a build, a copy or a root under a directory that another user can write is used"
    );
}

#[test]
fn a_directory_without_state_json_is_refused_by_the_files_path() {
    let fixture = Fixture::new("retire-no-state", NO_FINDINGS);
    let missing = format!("{} is missing", fixture.state.join("state.json").display());
    refused(
        &fixture,
        &key('1', INSTANCE),
        &missing,
        "a directory that is no runner's state reads as a host with no copy in force",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    std::fs::remove_file(build::record(&fixture.state, &fixture.build))
        .expect("the commit record is removed");
    refused(
        &fixture,
        &key('1', INSTANCE),
        "is not on disk",
        "the build is checked behind the read of state.json, so the hash of its binary \
         stands between the read of the copy in force and the write",
    );
    fixture.remove();
}

#[test]
fn a_state_json_that_another_user_can_write_is_refused_in_both_forms() {
    let fixture = Fixture::new("retire-state-shared", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    fixture.confirm_state(&campaign);
    let path = fixture.state.join("state.json");
    for mode in [0o620, 0o602] {
        shared(&path, mode);
        refused(
            &fixture,
            &campaign,
            &format!("{} is writable by its group or other users", path.display()),
            "a state.json that another user can write names the copy in force and the roots",
        );
    }
    assert_eq!(fixture.started(), Vec::<String>::new());
    shared(&path, 0o600);
    let (ended, out, _) = fixture.run(None);
    assert_eq!(ended, Ok(0));
    assert_eq!(listed_campaigns(&out), [campaign]);
    fixture.remove();
}

#[test]
fn the_second_form_refuses_a_confirm_state_behind_a_link_or_open_to_other_writers() {
    let fixture = Fixture::new("retire-dispose-private", NO_FINDINGS);
    let campaign = key('1', INSTANCE);
    let other = key('2', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    let own = fixture.state.join("roots").join(&campaign);
    crate::file::private_dir(&own).expect("the root");
    let state = fixture.confirm_state(&other);
    let confirm = own.join("confirm");
    std::os::unix::fs::symlink(state.parent().expect("a confirm directory"), &confirm)
        .expect("a link");
    let refused_by = |cause: &str, wrong: &str| {
        let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
        let refusal = ended.expect_err(wrong);
        assert!(
            refusal.starts_with(&format!("{}: ", confirm.join("state").display()))
                && refusal.ends_with(cause),
            "{wrong}: {refusal}"
        );
        assert_eq!((out.as_str(), err.as_str()), ("", ""), "{wrong}");
    };
    refused_by(
        "is not a directory",
        "a disposition is written under another root's confirm state",
    );
    std::fs::remove_file(&confirm).expect("the link leaves");
    shared(&fixture.confirm_state(&campaign), 0o770);
    refused_by(
        "is writable by its group or other users",
        "a disposition is written under a state that its group can write",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    shared(&confirm.join("state"), 0o700);
    fixture.remove();
}

#[test]
fn a_cursor_that_its_group_can_write_is_refused_by_both_forms_and_starts_no_child() {
    let fixture = Fixture::new("retire-cursor", "echo 'the disposition'");
    let campaign = key('1', INSTANCE);
    fixture.record(
        Some(&fixture.copy),
        None,
        &[root('1', INSTANCE, &fixture.build)],
    );
    let state = fixture.confirm_state(&campaign);
    let cursor = state.parent().expect("confirm").join("confirmed");
    crate::file::replace(&cursor, b"1").expect("the cursor");
    shared(&cursor, 0o620);
    let refusal = format!(
        "{} is writable by its group or other users",
        cursor.display()
    );
    let (ended, out, _) = fixture.run(None);
    assert_eq!(ended, Ok(EXIT_UNLISTED));
    let document: Value = serde_json::from_str(&out).expect("the document parses");
    assert_eq!(document["roots"][0]["error"], json!(refusal));
    let (ended, out, err) = fixture.run(Some((&campaign, "f1")));
    assert_eq!(
        (ended, out.as_str(), err.as_str()),
        (Err(refusal), "", ""),
        "the second form disposes a finding of a root that the first form refuses"
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    shared(&cursor, 0o600);
    let (ended, out, _) = fixture.run(Some((&campaign, "f1")));
    assert_eq!((ended, out.as_str()), (Ok(0), "the disposition\n"));
    fixture.remove();
}

#[test]
fn a_binary_that_fails_its_digest_is_named_ahead_of_a_missing_state_json() {
    let fixture = Fixture::new("retire-order-digest", NO_FINDINGS);
    let program = build::campaign(&fixture.state, &fixture.build);
    let mut script = std::fs::read(&program).expect("the stand-in campaign");
    script.extend_from_slice(b"echo changed\n");
    std::fs::write(&program, script).expect("a changed binary");
    refused(
        &fixture,
        &key('1', INSTANCE),
        "differs from its recorded SHA-256",
        "state.json is read ahead of the build's digests, so the hash of the binary stands \
         between the read of the copy in force and the write",
    );
    assert_eq!(fixture.started(), Vec::<String>::new());
    fixture.remove();
}

#[test]
fn a_directory_that_fails_its_check_is_named_ahead_of_every_read() {
    type Named = fn(&Fixture) -> PathBuf;
    let rows: [(&str, Named); 4] = [
        ("builds", |fixture| build::builds(&fixture.state)),
        ("build", |fixture| {
            build::dir(&fixture.state, &fixture.build)
        }),
        ("assignments", |fixture| state::assignments(&fixture.state)),
        ("roots", |fixture| state::roots(&fixture.state)),
    ];
    for (name, named) in rows {
        let fixture = Fixture::new(&format!("retire-order-{name}"), NO_FINDINGS);
        let campaign = key('1', INSTANCE);
        fixture.confirm_state(&campaign);
        std::fs::write(build::record(&fixture.state, &fixture.build), "{")
            .expect("a damaged commit record");
        let shared = named(&fixture);
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o770))
            .expect("a group-writable directory");
        let own = shared.display();
        for disposal in [None, Some((campaign.as_str(), "f1"))] {
            let (ended, _, _) = fixture.run(disposal);
            assert_eq!(
                ended,
                Err(format!(
                    "{own}: {own} is writable by its group or other users"
                )),
                "{name}, {disposal:?}: a file under a directory that another user can write \
                 is read ahead of the directory's check"
            );
        }
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o700))
            .expect("the directory is the user's alone again");
        fixture.remove();
    }
}

#[test]
fn a_removed_directory_stays_absent_behind_both_forms() {
    type Named = fn(&Fixture) -> PathBuf;
    let rows: [(&str, Named, Result<u8, &str>); 2] = [
        ("roots", |fixture| state::roots(&fixture.state), Ok(0)),
        (
            "builds",
            |fixture| build::builds(&fixture.state),
            Err("is not on disk"),
        ),
    ];
    for (name, named, outcome) in rows {
        let fixture = Fixture::new(&format!("retire-absent-{name}"), NO_FINDINGS);
        let campaign = key('1', INSTANCE);
        fixture.record(
            Some(&fixture.copy),
            None,
            &[root('1', INSTANCE, &fixture.build)],
        );
        let removed = named(&fixture);
        if removed.exists() {
            std::fs::remove_dir_all(&removed).expect("the directory is removed");
        }
        for disposal in [None, Some((campaign.as_str(), "f1"))] {
            let (ended, _, _) = fixture.run(disposal);
            let outcome = match (outcome, disposal) {
                (Ok(_), Some(_)) => Err("confirm/state"),
                (outcome, _) => outcome,
            };
            match (&ended, outcome) {
                (Ok(code), Ok(expected)) => assert_eq!(*code, expected, "{name}, {disposal:?}"),
                (Err(refusal), Err(cause)) => {
                    assert!(refusal.contains(cause), "{name}, {disposal:?}: {refusal}");
                }
                _ => panic!("{name}, {disposal:?}: {ended:?}"),
            }
            assert!(
                !crate::file::exists(&removed).expect("the path is read"),
                "{name}, {disposal:?}: a check that creates the directory leaves one behind a \
                 removed one"
            );
        }
        fixture.remove();
    }
}
