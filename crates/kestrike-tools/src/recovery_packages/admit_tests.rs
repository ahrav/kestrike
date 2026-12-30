//! Each expected value is the script's at the commit `admit_recorded.json` names, under Python 3.9.25:
//! an admitted repeat's record, bound set and identity, a refusal's sentence, or the class of a fault,
//! with the scratch directory as `{dir}`. Where the script's sentence holds the interpreter's reason
//! behind `is unreadable: ` or `is not JSON: `, the case checks the script's sentence through that
//! marker and the library's whole sentence from [`SENTENCES`] or [`REASONED`]. For a receipt nested
//! 1,000 levels deep and for 1,000 nested arrays the script refuses at its interpreter's recursion
//! limit and the library reads the document: those two cases assert that a refusal is recorded and
//! hold the library's own outcome. A row changes the
//! inputs its name states; a row of [`ordered`] holds two defects, so its sentence shows which check
//! runs first.

use std::path::Path;

use super::{Repeat, admit, carried, complete, complete_lines, copied, lines, named, parse, stem};
use crate::hardware_lane::artifact_name;
use crate::heap::{asked, limited, refusals};
use crate::hit_gate::run_support::{as_object_mut, at_mut, parsed};
use crate::hit_gate::statistics::tests::granting;
use crate::hit_gate::test_support::DIGEST;
use crate::hit_gate::{Kind, Lane, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::recovery_packages::repeat_support::{
    MANIFEST, MAPPINGS, RECORDED, REVISION, Row, Run, SUMMARY, Written, base, campaign, counts,
    entry, mappings, object, package, rewrite, row, run_id, spelled, stand_in, start, string,
    table, text, write_run,
};
use crate::recovery_packages::test_support::lines as example_lines;
use crate::recovery_packages::{Injection, Lines};
use crate::text::{Text, is_line_break};

/// The texts behind which the script's sentence holds the interpreter's reason.
const REASONS: [&str; 2] = ["is unreadable: ", "is not JSON: "];

fn credits(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Ok(Vec::new())
}

fn raises(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Err(Text::from("the lane cannot judge the receipt"))
}

/// One repeat the builder writes, with the inputs its row's name states changed: the run, the files
/// behind the write, the manifest (also handed to the builder where `built` holds), the package, the
/// lane, the receipt's path as given, the repeat written and the repeat whose identity `admit` takes.
/// A `pinned` case's row records the digests of the manifest parts and of the package handed to
/// `admit`.
struct Case {
    name: &'static str,
    package: &'static str,
    build: fn(&mut Run),
    after: fn(&Written),
    manifest: fn(&mut Value),
    built: bool,
    pinned: bool,
    spec: fn(&mut Object),
    lane: &'static Lane<'static>,
    path: fn(&Path) -> String,
    repeat: u64,
    identity: u64,
}

fn receipt_path(directory: &Path) -> String {
    format!("{}/receipt.json", spelled(directory))
}

fn case_of(name: &'static str) -> Case {
    Case {
        name,
        package: "CR-1",
        build: |_| {},
        after: |_| {},
        manifest: |_| {},
        built: false,
        pinned: false,
        spec: |_| {},
        lane: &stand_in,
        path: receipt_path,
        repeat: 1,
        identity: 1,
    }
}

fn tabled_case(row: Row) -> Case {
    Case {
        package: row.package,
        build: row.build,
        after: row.after,
        ..case_of(row.name)
    }
}

fn digest(path: &Path) -> Value {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return string("link"),
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Value::Null,
        Err(error) => panic!("{}: {error}", path.display()),
    };
    let status = file.metadata().expect("the opened entry has a status");
    assert!(status.is_file(), "{} is a regular file", path.display());
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).expect("the file reads");
    string(&crate::python::hexdigest(&bytes))
}

fn held_files(name: &str, written: &Written) {
    let files = object([
        ("receipt", digest(&written.receipt)),
        ("stdout", digest(&written.stdout)),
        ("stderr", digest(&written.stderr)),
    ]);
    let recorded = member(row(name), "files").expect("the row records its files");
    assert_eq!(
        json::line(&files),
        json::line(recorded),
        "{name}: the written files"
    );
}

/// `read_parts` returns the parts of `document` that `admit` reads for the package `spec`: the
/// manifest's platforms and the profile the package names, or `None` where the manifest holds no
/// such member.
fn read_parts(document: &Value, spec: &Object) -> Option<Value> {
    let Some(Value::String(profile)) = spec.get("profile") else {
        return None;
    };
    let Some(Value::Object(profiles)) = member(document, "profiles") else {
        return None;
    };
    Some(object([
        ("platforms", member(document, "platforms")?.clone()),
        ("profile", profiles.get_text(profile)?.clone()),
    ]))
}

/// `admitted` returns the outcome of admitting the repeat `case` writes into a new scratch directory,
/// and that directory's path.
fn admitted(case: &Case, name: &str) -> (Result<Repeat, Refusal>, String) {
    admitted_in(&Scratch::new("recovery-admit"), case, name)
}

fn admitted_in(scratch: &Scratch, case: &Case, name: &str) -> (Result<Repeat, Refusal>, String) {
    let mut document = MANIFEST.clone();
    (case.manifest)(&mut document);
    let mut run = Run::new(case.package);
    (case.build)(&mut run);
    if case.built {
        run.document = Some(document.clone());
    }
    let written = write_run(&scratch.0, campaign(case.package), case.repeat, &run);
    (case.after)(&written);
    held_files(name, &written);
    let mut spec = package(&document, case.package);
    (case.spec)(&mut spec);
    let handed = [
        ("manifest", read_parts(&document, &spec)),
        ("spec", Some(Value::Object(spec.clone()))),
    ];
    for (key, handed) in handed {
        let pinned = member(row(name), key);
        assert_eq!(
            pinned.is_some(),
            case.pinned,
            "{name}: a pinned row holds its {key}"
        );
        if let Some(pinned) = pinned {
            let handed = handed.expect("a pinned row's package names a profile of the manifest");
            let digest = crate::python::hexdigest(json::line_sorted(&handed).as_bytes());
            assert_eq!(
                string(&digest),
                *pinned,
                "{name}: the {key} handed to admit"
            );
        }
    }
    let path = Text::from((case.path)(&scratch.0));
    let identity = format!(
        "{}-{}-r{}",
        campaign(case.package),
        case.package,
        case.identity
    );
    let outcome = admit(
        case.lane,
        &document,
        &Text::from(DIGEST),
        &spec,
        &Text::from(identity),
        &path,
        &Text::from(REVISION),
    );
    (outcome, spelled(&scratch.0))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn written(value: &Value, directory: &str) -> String {
    let spelled = json::line(&string(directory));
    json::line(value).replace(&spelled[1..spelled.len() - 1], "{dir}")
}

/// `expanded` is the recorded `sentence` with `directory` in place of `{dir}`. `Text::repr` quotes each
/// expanded path that the recorded sentence quotes from `'{dir}` to the next `'`, choosing its quotes
/// by the path's characters.
fn expanded(sentence: &str, directory: &str) -> String {
    let mut found = String::new();
    let mut rest = sentence;
    while let Some(at) = rest.find("'{dir}") {
        found.push_str(&rest[..at].replace("{dir}", directory));
        let quoted = &rest[at + 1..];
        let end = quoted.find('\'').expect("a quoted path closes");
        found.push_str(&Text::from(quoted[..end].replace("{dir}", directory)).repr());
        rest = &quoted[end + 1..];
    }
    found.push_str(&rest.replace("{dir}", directory));
    found
}

/// `refused_as` holds `refusal` to the recorded `template`, with `directory` in place of `{dir}` where
/// one is given. A row with `whole` holds the interpreter's reason behind the first marker of
/// [`REASONS`] in its template: the library's sentence starts with the expanded template through that
/// marker and equals `whole`. Every other row's sentence equals the expanded template, a marker that
/// the sentence quotes included.
fn refused_as(
    name: &str,
    refusal: &Refusal,
    template: &str,
    directory: Option<&str>,
    whole: Option<String>,
) {
    assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
    let sentence = refusal.to_string();
    let expand = |text: &str| directory.map_or_else(|| text.to_owned(), |at| expanded(text, at));
    let Some(whole) = whole else {
        assert_eq!(sentence, expand(template), "{name}");
        return;
    };
    let head = REASONS
        .iter()
        .filter_map(|reason| {
            template
                .find(reason)
                .map(|at| &template[..at + reason.len()])
        })
        .min_by_key(|head| head.len())
        .unwrap_or_else(|| panic!("{name}: {template:?} holds a marker of a reason"));
    assert!(sentence.starts_with(&expand(head)), "{name}: {sentence}");
    assert_eq!(sentence, whole, "{name}");
}

/// The residual line quotes a marker from [`REASONS`] as witness text, so the template comparison
/// must include the text after the marker.
#[test]
fn a_sentence_that_quotes_a_reason_marker_is_held_whole() {
    let quoted = "the residual line does not carry the declared witness 'x is not JSON: y'";
    let refusal = Refusal::refused(Text::from(quoted));
    refused_as("quoted", &refusal, quoted, None, None);
    let held = |template: &'static str, whole: Option<&'static str>| {
        let refusal = refusal.clone();
        std::panic::catch_unwind(move || {
            refused_as("held", &refusal, template, None, whole.map(str::to_owned));
        })
        .is_ok()
    };
    let other = "the residual line does not carry the declared witness 'x is not JSON: z'";
    assert!(!held(other, None));
    assert!(held(other, Some(quoted)));
    assert!(!held(other, Some(other)));
    let unmarked = "the residual line does not carry the declared witness 'x'";
    assert!(!held(unmarked, Some(quoted)));
}

#[test]
fn each_placeholder_of_a_sentence_takes_the_directory() {
    let sentence = "at {dir}/a and '{dir}/b' and {dir}/c";
    assert_eq!(
        expanded(sentence, "/d'e"),
        "at /d'e/a and \"/d'e/b\" and /d'e/c"
    );
    assert_eq!(expanded(sentence, "/d"), "at /d/a and '/d/b' and /d/c");
}

/// `spelled` returns a UTF-8 path's own text and panics for a path that holds the byte 0xFF, so a
/// fixture names the path its files stand at.
#[test]
#[should_panic(expected = "is a path in UTF-8")]
fn a_path_outside_utf8_has_no_spelling() {
    use std::os::unix::ffi::OsStrExt;
    assert_eq!(spelled(Path::new("/d/\u{e9}")), "/d/\u{e9}");
    spelled(Path::new(std::ffi::OsStr::from_bytes(b"/d/\xff")));
}

fn agrees(name: &str, outcome: &Result<Repeat, Refusal>, directory: &str) {
    let recorded = row(name);
    match (
        outcome,
        member(recorded, "admitted"),
        member(recorded, "refused"),
    ) {
        (Ok(repeat), Some(expected), _) => {
            let record = Value::Object(repeat.record().clone());
            let field =
                |key| json::line(member(expected, key).expect("an admission holds its key"));
            assert_eq!(written(&record, directory), field("record"), "{name}");
            let bound: Vec<Value> = repeat.bound().iter().cloned().map(Value::String).collect();
            assert_eq!(json::line(&Value::Array(bound)), field("bound"), "{name}");
            let identity = Value::Object(repeat.identity().clone());
            assert_eq!(json::line(&identity), field("identity"), "{name}");
        }
        (Err(refusal), _, Some(expected)) => {
            let whole = SENTENCES
                .iter()
                .find(|(row, _)| *row == name)
                .map(|(_, whole)| expanded(whole, directory));
            refused_as(name, refusal, text(expected), Some(directory), whole);
        }
        (Err(refusal), None, None) => {
            assert!(member(recorded, "fault").is_some(), "{name}: {recorded:?}");
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (outcome, ..) => panic!("{name}: {outcome:?} against the recorded {recorded:?}"),
    }
}

/// The recorder ran the 40 rows under a manifest that changes each platform's `supported`, the two
/// recovery profiles' `platforms`, the interface's `repeats` and `legs` and each package's
/// `authority`, and they run here under the committed one. `admit` hands the manifest's `platforms`
/// and the profile to the lane, and reads the profile's `roles` and the role's first case, which both
/// manifests share; [`stand_in`] judges the receipt and the revision alone, so both manifests give
/// the same refusals.
#[test]
fn each_row_of_the_table_is_refused_with_its_recorded_sentence() {
    let rows = table();
    assert_eq!(rows.len(), 40);
    let names: Vec<String> = rows.iter().map(|row| row.name.to_owned()).collect();
    let recorded: Vec<String> = recorded_rows("table/")
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .collect();
    assert_eq!(names, recorded);
    for tabled in rows {
        let case = tabled_case(tabled);
        let name = format!("table/{}", case.name);
        let (outcome, directory) = admitted(&case, &name);
        assert!(member(row(&name), "refused").is_some(), "{name}");
        agrees(&name, &outcome, &directory);
    }
}

#[test]
fn the_repeat_of_each_package_is_admitted_with_the_recorded_record_set_and_identity() {
    for package in ["CR-1", "PK-1"] {
        let name = format!("admit/admitted {package}");
        let (outcome, directory) = admitted(
            &Case {
                package,
                ..case_of(package)
            },
            &name,
        );
        agrees(&name, &outcome, &directory);
        let repeat = outcome.expect("the repeat is admitted");
        let record = Value::Object(repeat.record().clone());
        let recorded_digest = |path: [&str; 2]| {
            let found = member(
                member(&record, path[0]).expect("the record holds it"),
                path[1],
            );
            Text::from(text(found.expect("the record holds the digest")))
        };
        assert_eq!(
            *repeat.receipt_digest(),
            recorded_digest(["receipt", "sha256"])
        );
        assert_eq!(
            *repeat.stderr_digest(),
            recorded_digest(["artifacts", "stderr"])
        );
        assert_eq!(
            *repeat.authority(),
            recorded_digest(["measurements", "authority"])
        );
        assert_eq!(
            *repeat.coverage(),
            recorded_digest(["measurements", "coverage"])
        );
    }
}

fn witnesses(document: &mut Value) -> &mut Vec<Value> {
    let found = manifest_case(document).get_mut("witnesses");
    let Some(Value::Array(witnesses)) = found else {
        panic!("the case declares its witnesses");
    };
    witnesses
}

fn manifest_case(document: &mut Value) -> &mut Object {
    let spec = package(document, "CR-1");
    let field = |key: &str| text(spec.get(key).expect("the package names it")).to_owned();
    let mut value = document;
    for key in [
        "profiles",
        &field("profile"),
        "roles",
        &field("role"),
        "cases",
    ] {
        let Value::Object(object) = value else {
            panic!("{key} is read from an object");
        };
        value = object.get_mut(key).expect("the manifest holds the key");
    }
    match value {
        Value::Array(cases) => match &mut cases[0] {
            Value::Object(case) => case,
            other => panic!("a case is an object, not {other:?}"),
        },
        other => panic!("cases are a list, not {other:?}"),
    }
}

fn appended(path: &Path, bytes: &[u8]) {
    let mut data = std::fs::read(path).expect("the artifact reads");
    data.extend_from_slice(bytes);
    rewrite(path, &data);
}

fn unreadable(path: &Path) {
    std::fs::remove_file(path).expect("the file is removed");
    std::os::unix::fs::symlink("/proc/self/mem", path).expect("the link is made");
}

fn doubled(directory: &Path) -> String {
    format!("{}//./receipt.json", spelled(directory))
}

/// `printed` returns the four lines of repeat 1 of CR-1 in the run builder's order and appends `end`
/// to each line.
fn printed(end: &str) -> String {
    let printed = [
        ("controller-reset", base("controller-reset")),
        ("persisted", base("persisted")),
        (
            "retained",
            base("retained").replace("{run}", &run_id("CR-1")),
        ),
        ("residual", base("residual")),
    ];
    printed
        .iter()
        .map(|(name, detail)| format!("observe: {name} {detail}{end}"))
        .collect()
}

fn crlf_stderr(run: &mut Run) {
    run.raw = Some(printed("\r\n"));
}

fn further() -> Vec<Case> {
    vec![
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("observe: residual ", Value::Bool(true));
                });
            },
            ..case_of("a witness count of true")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            ..case_of("an empty declared witness")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("", Value::Integer(0_u64.into()));
                });
            },
            ..case_of("an empty declared witness counted as zero")
        },
        Case {
            build: crlf_stderr,
            ..case_of("CR LF line ends")
        },
        Case {
            after: |written| {
                appended(&written.stdout, b"\xff");
                appended(&written.stderr, b"noise \xed\xa0\x80 \xe2\x82\n");
            },
            ..case_of("bytes outside UTF-8 in both artifacts")
        },
        Case {
            after: |written| {
                let data = std::fs::read(&written.receipt).expect("the receipt reads");
                rewrite(
                    &written.receipt,
                    &[b"\xef\xbb\xbf".as_slice(), &data].concat(),
                );
            },
            ..case_of("a receipt with a byte order mark")
        },
        Case {
            path: doubled,
            ..case_of("a receipt path with a doubled slash and a dot")
        },
        Case {
            path: doubled,
            after: |written| std::fs::remove_file(&written.stdout).expect("stdout is removed"),
            ..case_of("the absent artifacts of a doubled-slash path")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("summary", string(SUMMARY));
                });
            },
            ..case_of("a summary that is a text")
        },
        Case {
            build: |run| {
                let residual = base("residual");
                run.line(
                    "residual",
                    residual.replace("filling +0 ", "filling +0\x0c"),
                );
            },
            ..case_of("a form feed in a detail")
        },
        Case {
            build: |run| {
                let detail = base("controller-reset");
                run.stdout_extra = format!("observe: controller-reset {detail}\n");
            },
            ..case_of("a stdout line of the injection's name")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let Some(Value::Array(events)) = entry(section).get_mut("observed") else {
                        panic!("the observed events are a list");
                    };
                    let last = events.last().cloned().expect("an event is observed");
                    events.push(last);
                });
            },
            ..case_of("two receipt events of one name")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| entry(section).insert("id", string("other::case")));
            },
            ..case_of("a case entry of another id")
        },
        Case {
            build: |run| run.stdout_extra = format!("noise\r{OTHER}\n"),
            ..case_of("a summary line behind a lone carriage return")
        },
        Case {
            build: |run| {
                run.stdout_extra = format!("noise\r{OTHER}\n");
                run.edit = Some(both_summaries);
            },
            ..case_of("a summary line behind a lone carriage return, recorded")
        },
        Case {
            after: |written| appended(&written.stderr, format!("{OTHER}\n").as_bytes()),
            ..case_of("a summary line in the raw stderr artifact")
        },
        Case {
            build: |run| run.edit = Some(both_summaries),
            after: |written| appended(&written.stderr, format!("{OTHER}\n").as_bytes()),
            ..case_of("a summary line in the raw stderr artifact, recorded")
        },
        Case {
            package: "PK-1",
            build: |run| {
                let kill = base("process-kill").replace("signal 9 ", "signal 15 ");
                run.line("process-kill", kill);
                run.stdout_extra = "noise observe: process-kill signal 9 end\n".to_owned();
            },
            ..case_of("a kill line without the declared signal")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    mappings(section).remove("sha256");
                    entry(section).remove("mappings_after");
                });
            },
            ..case_of("no mappings digest at either end")
        },
        Case {
            build: |run| {
                run.order = Some(vec![
                    "persisted",
                    "controller-reset",
                    "retained",
                    "residual",
                ]);
            },
            ..case_of("a persisted line ahead of the injection")
        },
        Case {
            build: |run| {
                run.order = Some(vec![
                    "retained",
                    "controller-reset",
                    "persisted",
                    "residual",
                ]);
            },
            ..case_of("a retained line ahead of the injection")
        },
        Case {
            build: |run| {
                run.order = Some(vec![
                    "residual",
                    "controller-reset",
                    "persisted",
                    "retained",
                ]);
            },
            ..case_of("a residual line ahead of the injection")
        },
        Case {
            manifest: roles_list,
            spec: |spec| spec.insert("role", parsed("-1")),
            build: |run| run.edit = Some(|section| start(section, "role", parsed("-1"))),
            ..case_of("a list of roles read by -1")
        },
        Case {
            manifest: roles_list,
            spec: |spec| spec.insert("role", Value::Bool(true)),
            build: |run| run.edit = Some(|section| start(section, "role", Value::Bool(true))),
            ..case_of("a list of roles read by true")
        },
    ]
}

/// `roles_list` replaces the CR-1 profile's roles with a list of one role whose `cases` is empty,
/// followed by the owner.
fn roles_list(document: &mut Value) {
    listed_roles(document, 1);
}

/// `listed_roles` replaces the CR-1 profile's roles with a list of `empty` roles whose `cases` are
/// empty, followed by the owner.
fn listed_roles(document: &mut Value, empty: usize) {
    let Some(Value::Object(roles)) = cr1_profile(document).remove("roles") else {
        panic!("the profile's roles are an object");
    };
    let owner = roles
        .get("owner")
        .expect("the profile has its owner")
        .clone();
    let mut listed = vec![object([("cases", Value::Array(Vec::new()))]); empty];
    listed.push(owner);
    cr1_profile(document).insert("roles", Value::Array(listed));
}

fn witnessed(document: &mut Value, witness: &str) {
    witnesses(document).push(string(witness));
}

fn noise(run: &mut Run, witness: &str) {
    run.stdout_extra = format!("noise {witness} end\n");
}

fn nested(path: &Path, depth: usize) {
    let data = std::fs::read(path).expect("the receipt reads");
    let text = std::str::from_utf8(&data).expect("the receipt is UTF-8");
    let section = "\"hardware\": {";
    assert_eq!(text.matches(section).count(), 1);
    let member = format!("\"nested\": {}{}, ", "[".repeat(depth), "]".repeat(depth));
    rewrite(
        path,
        text.replace(section, &format!("{section}{member}"))
            .as_bytes(),
    );
}

fn unsummarized(written: &Written) {
    let data = std::fs::read_to_string(&written.stdout).expect("stdout reads");
    rewrite(
        &written.stdout,
        data.replace(&format!("{SUMMARY}\n"), "").as_bytes(),
    );
}

fn further_shapes() -> Vec<Case> {
    vec![
        Case {
            package: "PK-1",
            build: |run| {
                let kill = base("process-kill").replace("signal 9 ", "signal 15 ");
                run.line("process-kill", kill);
                run.line("residual", "filling 0");
                run.stdout_extra = "noise observe: process-kill signal 9 end\n".to_owned();
            },
            ..case_of("a kill line without the declared signal and a residual line off its shape")
        },
        Case {
            build: |run| {
                run.episode = Some("other");
                run.edit = Some(|section| start(section, "role", string("other")));
            },
            ..case_of("another episode and a start of another role")
        },
        Case {
            manifest: |document| witnessed(document, "observe: residual filling +1"),
            built: true,
            build: |run| noise(run, "observe: residual filling +1"),
            ..case_of("a residual line without its declared witness")
        },
        Case {
            manifest: |document| witnessed(document, "observe: persisted captured slot 1"),
            built: true,
            build: |run| noise(run, "observe: persisted captured slot 1"),
            ..case_of("a persisted line without its declared witness")
        },
        Case {
            manifest: |document| witnessed(document, "observe: controller-reset cc 0x1"),
            built: true,
            build: |run| noise(run, "observe: controller-reset cc 0x1"),
            ..case_of("an injection line without its declared witness")
        },
        Case {
            manifest: roles_list,
            spec: |spec| spec.insert("role", parsed("-3")),
            build: |run| run.edit = Some(|section| start(section, "role", parsed("-3"))),
            ..case_of("a list of roles read by -3")
        },
        Case {
            manifest: roles_list,
            spec: |spec| spec.insert("role", parsed("9223372036854775808")),
            build: |run| {
                run.edit = Some(|section| start(section, "role", parsed("9223372036854775808")));
            },
            ..case_of("a list of roles read by 2**63")
        },
        Case {
            manifest: |document| listed_roles(document, 2),
            spec: |spec| spec.insert("role", parsed("-1")),
            build: |run| run.edit = Some(|section| start(section, "role", parsed("-1"))),
            pinned: true,
            ..case_of("a list of three roles read by -1")
        },
        Case {
            manifest: |document| {
                manifest_case(document).insert("witnesses", string("xyz"));
            },
            ..case_of("witnesses that are a text")
        },
        Case {
            manifest: |document| {
                let declared = object([
                    ("observe: residual ", Value::Integer(1_u64.into())),
                    ("an absent witness", Value::Integer(2_u64.into())),
                ]);
                manifest_case(document).insert("witnesses", declared);
            },
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("observe: residual ", Value::Integer(1_u64.into()));
                });
            },
            ..case_of("witnesses that are an object")
        },
        Case {
            manifest: |document| {
                let surrogate = Text::from_code_points([0xdc80]).expect("a code point");
                witnesses(document).push(Value::String(surrogate));
            },
            ..case_of("a declared witness with a lone surrogate")
        },
        Case {
            manifest: |document| {
                let Some(Value::Object(roles)) = cr1_profile(document).get_mut("roles") else {
                    panic!("the profile's roles are an object");
                };
                let Some(Value::Object(owner)) = roles.get_mut("owner") else {
                    panic!("the owner role is an object");
                };
                owner.remove("cases");
            },
            ..case_of("a role without its cases member")
        },
        Case {
            spec: |spec| spec.insert("injection", Value::Integer(5_u64.into())),
            ..case_of("an injection of a number")
        },
        Case {
            manifest: |document| {
                let Some(Value::Object(roles)) = cr1_profile(document).get_mut("roles") else {
                    panic!("the profile's roles are an object");
                };
                let owner = roles.get("owner").expect("the owner role").clone();
                roles.insert("0", owner);
            },
            spec: |spec| spec.insert("role", Value::Integer(0_u64.into())),
            build: |run| {
                run.edit = Some(|section| start(section, "role", Value::Integer(0_u64.into())));
            },
            pinned: true,
            ..case_of("an integer role over an object of roles")
        },
        Case {
            after: |written| {
                let data = std::fs::read(&written.stderr).expect("stderr reads");
                let ahead = format!("\x1f{OTHER}\n");
                rewrite(&written.stderr, &[ahead.as_bytes(), &data].concat());
            },
            ..case_of("a summary line behind a unit separator at the start of stderr")
        },
        Case {
            manifest: replaced,
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    for witness in ["out=\u{fffd}", "err=\u{fffd}"] {
                        counts(section).insert(witness, Value::Integer(1_u64.into()));
                    }
                });
            },
            after: |written| {
                appended(&written.stdout, b"out=\xff\n");
                appended(&written.stderr, b"err=\xff\n");
            },
            pinned: true,
            ..case_of("a replacement character in each artifact counted as a witness")
        },
        Case {
            build: |run| run.edit = Some(both_summaries),
            ..case_of("a receipt summary with an extra item")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let summary = Value::Array(vec![string(OTHER), string(SUMMARY)]);
                    entry(section).insert("summary", summary);
                });
            },
            after: |written| appended(&written.stderr, format!("{OTHER}\n").as_bytes()),
            ..case_of("a reversed receipt summary")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let summary = Value::Array(vec![Value::Integer(1_u64.into())]);
                    entry(section).insert("summary", summary);
                });
            },
            ..case_of("a summary item that is no text")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).remove("summary");
                });
            },
            after: unsummarized,
            ..case_of("no printed summary and none recorded")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("summary", Value::Array(Vec::new()));
                });
            },
            after: unsummarized,
            ..case_of("no printed summary and an empty one recorded")
        },
        Case {
            repeat: 2,
            identity: 2,
            ..case_of("repeat 2 under its own identity")
        },
        Case {
            repeat: 2,
            ..case_of("repeat 2 under the identity of repeat 1")
        },
    ]
}

const OTHER: &str =
    "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.50s";

fn replaced(document: &mut Value) {
    witnesses(document).extend([string("out=\u{fffd}"), string("err=\u{fffd}")]);
}

fn absent_witnesses(document: &mut Value, names: [&str; 2]) {
    let declared = names.map(|name| (name, Value::Integer(1_u64.into())));
    manifest_case(document).insert("witnesses", object(declared));
}

fn start_without_case(section: &mut Object) {
    match entry(section).get_mut("start") {
        Some(Value::Object(start)) => {
            start.remove("case");
        }
        other => panic!("the start event is an object, not {other:?}"),
    }
}

/// `follow` returns the recorder's final cases: a two-item summary starting with the printed summary, a
/// declared witness that the receipt counts once more than the artifacts hold, an object of two
/// absent witnesses in each order, and a package case of null beside a defect that `admit` checks
/// before validating the case text and another that `admit` checks afterward.
fn follow() -> Vec<Case> {
    vec![
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let summary = vec![string(SUMMARY), Value::Integer(1_u64.into())];
                    entry(section).insert("summary", Value::Array(summary));
                });
            },
            ..case_of("a summary item that is no text behind the printed summary")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let surrogate = Text::from_code_points([0xdc80]).expect("a code point");
                    let summary = vec![string(SUMMARY), Value::String(surrogate)];
                    entry(section).insert("summary", Value::Array(summary));
                });
            },
            ..case_of("a summary item with a lone surrogate behind the printed summary")
        },
        Case {
            manifest: replaced,
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    for (witness, count) in [("out=\u{fffd}", 2_u64), ("err=\u{fffd}", 1)] {
                        counts(section).insert(witness, Value::Integer(count.into()));
                    }
                });
            },
            after: |written| {
                appended(&written.stdout, b"out=\xff\n");
                appended(&written.stderr, b"err=\xff\n");
            },
            pinned: true,
            ..case_of("a replacement character counted twice by the receipt")
        },
        Case {
            manifest: |document| {
                absent_witnesses(document, ["an absent witness", "another absent witness"]);
            },
            pinned: true,
            ..case_of("witnesses that are an object of two absent witnesses")
        },
        Case {
            manifest: |document| {
                absent_witnesses(document, ["another absent witness", "an absent witness"]);
            },
            pinned: true,
            ..case_of("witnesses that are an object of two absent witnesses in the other order")
        },
        Case {
            spec: |spec| spec.insert("case", Value::Null),
            build: |run| {
                run.edit = Some(|section| {
                    start_without_case(section);
                    mappings(section).remove("volume");
                });
            },
            pinned: true,
            ..case_of("a package case of null and no bound volume")
        },
        Case {
            spec: |spec| spec.insert("case", Value::Null),
            build: |run| run.edit = Some(start_without_case),
            after: |written| std::fs::remove_file(&written.stdout).expect("stdout is removed"),
            pinned: true,
            ..case_of("a package case of null and no raw stdout artifact")
        },
    ]
}

fn both_summaries(section: &mut Object) {
    let summary = Value::Array(vec![string(SUMMARY), string(OTHER)]);
    entry(section).insert("summary", summary);
}

fn cr1_profile(document: &mut Value) -> &mut Object {
    let Value::Object(document) = document else {
        panic!("the manifest is an object");
    };
    match document.get_mut("profiles") {
        Some(Value::Object(profiles)) => match profiles.get_mut("cr1-controller-reset") {
            Some(Value::Object(profile)) => profile,
            other => panic!("the profile is an object, not {other:?}"),
        },
        other => panic!("the profiles are an object, not {other:?}"),
    }
}

fn faults() -> Vec<Case> {
    vec![
        Case {
            after: |written| {
                std::fs::remove_file(&written.receipt).expect("the receipt is removed")
            },
            ..case_of("an absent receipt")
        },
        Case {
            after: |written| rewrite(&written.receipt, b"{"),
            ..case_of("a receipt that is no JSON")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"[]"),
            ..case_of("a receipt that is a list")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"{\"envelope\": {}}"),
            ..case_of("a receipt without its hardware section")
        },
        Case {
            lane: &credits,
            after: |written| rewrite(&written.receipt, b"{\"hardware\": []}"),
            ..case_of("a hardware section that is a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.remove("cases");
                });
            },
            ..case_of("a section without cases")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| section.insert("cases", Value::Array(Vec::new())))
            },
            ..case_of("an empty cases list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.insert("cases", Value::Array(vec![Value::Integer(5_u64.into())]));
                });
            },
            ..case_of("a case entry that is a number")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("host", string("i-1"))),
            ..case_of("a host that is a text")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    section.insert("platform", Value::Array(vec![string("x86_64-nitro-ebs")]));
                });
            },
            ..case_of("a platform that is a list")
        },
        Case {
            build: |run| run.edit = Some(|section| entry(section).insert("observed", Value::Null)),
            ..case_of("observed events that are null")
        },
        Case {
            lane: &raises,
            ..case_of("a lane that raises")
        },
        Case {
            after: |written| unreadable(&written.receipt),
            ..case_of("a receipt whose read fails")
        },
        Case {
            after: |written| unreadable(&written.stdout),
            ..case_of("a raw stdout artifact whose read fails")
        },
        Case {
            spec: |spec| {
                spec.remove("profile");
            },
            ..case_of("a package without a profile")
        },
        Case {
            spec: |spec| spec.insert("profile", string("absent")),
            ..case_of("a profile the manifest lacks")
        },
        Case {
            spec: |spec| {
                spec.remove("role");
            },
            ..case_of("a package without a role")
        },
        Case {
            spec: |spec| {
                spec.remove("case");
            },
            ..case_of("a package without a case")
        },
    ]
}

fn manifest_faults() -> Vec<Case> {
    vec![
        Case {
            manifest: |document| {
                let spec = package(document, "CR-1");
                let role = text(spec.get("role").expect("the package names its role")).to_owned();
                let mut value = &mut *document;
                for key in [
                    "profiles",
                    text(spec.get("profile").expect("a profile")),
                    "roles",
                    &role,
                ] {
                    let Value::Object(object) = value else {
                        panic!("{key} is read from an object");
                    };
                    value = object.get_mut(key).expect("the manifest holds the key");
                }
                let Value::Object(role) = value else {
                    panic!("the role is an object");
                };
                role.insert("cases", Value::Array(Vec::new()));
            },
            ..case_of("a role without cases")
        },
        Case {
            manifest: |document| {
                manifest_case(document).remove("witnesses");
            },
            ..case_of("a case without witnesses")
        },
        Case {
            manifest: |document| {
                manifest_case(document).remove("restoration");
            },
            ..case_of("a case without a restoration")
        },
        Case {
            manifest: |document| witnesses(document).push(Value::Integer(5_u64.into())),
            ..case_of("a declared witness that is a number")
        },
        Case {
            spec: |spec| spec.insert("injection", string("power-loss")),
            ..case_of("an unknown injection")
        },
        Case {
            manifest: |document| {
                manifest_case(document).insert("witnesses", Value::Integer(5_u64.into()));
            },
            ..case_of("witnesses that are a number")
        },
        Case {
            spec: |spec| spec.insert("case", Value::Null),
            build: |run| run.edit = Some(start_without_case),
            ..case_of("a package case of null and a start without a case")
        },
        Case {
            manifest: |document| {
                if let Value::Object(document) = document {
                    document.remove("profiles");
                }
            },
            ..case_of("a manifest without profiles")
        },
        Case {
            manifest: |document| {
                if let Value::Object(document) = document {
                    document.remove("platforms");
                }
            },
            ..case_of("a manifest without platforms")
        },
        Case {
            manifest: |document| {
                cr1_profile(document).remove("roles");
            },
            ..case_of("a profile without roles")
        },
        Case {
            spec: |spec| {
                spec.remove("injection");
            },
            ..case_of("a package without an injection")
        },
        Case {
            manifest: |document| {
                let Some(Value::Object(roles)) = cr1_profile(document).get_mut("roles") else {
                    panic!("the profile's roles are an object");
                };
                let Some(Value::Object(owner)) = roles.get_mut("owner") else {
                    panic!("the owner role is an object");
                };
                owner.insert("cases", string("abc"));
            },
            ..case_of("role cases that are a text")
        },
    ]
}

/// Each further row of the recorded document under `admit/` gives the script's outcome: the
/// admissions, the refusals the self-test leaves unfired, and each fault, whose recorded value is the
/// class of the script's exception.
#[test]
fn each_further_row_gives_the_scripts_outcome() {
    let cases: Vec<Case> = further()
        .into_iter()
        .chain(faults())
        .chain(manifest_faults())
        .chain(further_bindings())
        .chain(ordered())
        .chain(further_shapes())
        .chain(follow())
        .collect();
    let mut expected: Vec<String> = recorded_rows("admit/")
        .into_iter()
        .map(|(name, _)| name.to_owned())
        .filter(|name| !name.starts_with("admitted ") && !STATED.contains(&name.as_str()))
        .collect();
    let mut named: Vec<String> = cases.iter().map(|case| case.name.to_owned()).collect();
    expected.sort();
    named.sort();
    assert_eq!(named, expected);
    for case in &cases {
        let name = format!("admit/{}", case.name);
        let (outcome, directory) = admitted(case, &name);
        checked(case.name, &outcome, &directory);
    }
}

/// Separate cases hold these rows: the first three where the script and the library differ, and the
/// last two beside the nested receipt that the library admits, with the count of the lane's calls.
const STATED: [&str; 5] = [
    "a receipt in UTF-16",
    "a list of profiles read by an integer",
    "a receipt nested 1000 levels deep",
    "a receipt nested 1001 levels deep",
    "the admitted control of the nested receipts",
];

/// `checked` holds the outcome of the row `name` under `admit/` to the recorded one, and a fault to
/// the library's sentence in [`FAULTS`].
fn checked(name: &str, outcome: &Result<Repeat, Refusal>, directory: &str) {
    let row_name = format!("admit/{name}");
    agrees(&row_name, outcome, directory);
    let faulted = FAULTS.iter().find(|(row, _)| *row == name);
    assert_eq!(
        faulted.is_some(),
        member(row(&row_name), "fault").is_some(),
        "{name}"
    );
    if let Some((_, sentence)) = faulted {
        let refusal = outcome.as_ref().expect_err(name);
        assert_eq!(refusal.to_string(), expanded(sentence, directory), "{name}");
    }
}

/// A scratch directory whose name holds `é`, which `json::line` escapes, and an apostrophe, which
/// turns the quotes of `Text::repr` to double quotes, gives the recorded record, refusal and fault.
#[test]
fn a_scratch_name_that_json_and_repr_escape_gives_the_recorded_outcomes() {
    let quoted = [
        "an absent receipt",
        "a raw stdout artifact whose read fails",
    ];
    let cases = faults()
        .into_iter()
        .filter(|case| quoted.contains(&case.name))
        .chain([case_of("admitted CR-1")]);
    let mut count = 0;
    for case in cases {
        let scratch = Scratch::new("recovery-admit-\u{e9}'");
        let (outcome, directory) = admitted_in(&scratch, &case, &format!("admit/{}", case.name));
        assert!(directory.contains("\u{e9}'"), "{directory}");
        checked(case.name, &outcome, &directory);
        count += 1;
    }
    assert_eq!(count, 3);
}

/// Where the scratch directory's name holds both reason markers, a sentence without an interpreter's
/// reason must match in full; a sentence with a reason must match through its recorded marker.
#[test]
fn a_scratch_name_that_holds_each_reason_marker_gives_the_recorded_refusals() {
    let tabled = table()
        .into_iter()
        .find(|row| row.name == "a receipt with a repeated key")
        .expect("the table holds the row");
    let repeated = tabled_case(tabled);
    let absent = faults()
        .into_iter()
        .find(|case| case.name == "an absent receipt")
        .expect("the faults hold the row");
    for (case, name) in [
        (repeated, "table/a receipt with a repeated key"),
        (absent, "admit/an absent receipt"),
    ] {
        let scratch = Scratch::new("recovery-admit-is not JSON: is unreadable: ");
        let (outcome, directory) = admitted_in(&scratch, &case, name);
        assert!(
            REASONS.iter().all(|reason| directory.contains(reason)),
            "{directory}"
        );
        agrees(name, &outcome, &directory);
    }
}

/// Where the manifest's `profiles` is a list, the package's integer `profile` reads a profile and the
/// script admits the repeat; the library requires a text profile name, so `admit` returns a fault.
#[test]
fn a_list_of_profiles_read_by_an_integer_is_a_fault_where_the_script_admits_it() {
    let name = "admit/a list of profiles read by an integer";
    let (outcome, _) = admitted(
        &Case {
            manifest: |document| {
                let profile = Value::Object(cr1_profile(document).clone());
                if let Value::Object(document) = document {
                    document.insert("profiles", Value::Array(vec![profile]));
                }
            },
            spec: |spec| spec.insert("profile", Value::Integer(0_u64.into())),
            build: |run| {
                run.edit = Some(|section| start(section, "profile", Value::Integer(0_u64.into())));
            },
            ..case_of("a list of profiles read by an integer")
        },
        name,
    );
    assert!(member(row(name), "admitted").is_some());
    let refusal = outcome.expect_err("the library's lane takes a text");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(refusal.to_string(), "the package's profile is no text: 0");
}

#[test]
fn a_receipt_in_utf16_is_refused_where_the_script_admits_it() {
    let (outcome, directory) = admitted(
        &Case {
            after: |written| {
                let receipt = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
                let mut data = vec![0xff, 0xfe];
                data.extend(receipt.encode_utf16().flat_map(u16::to_le_bytes));
                rewrite(&written.receipt, &data);
            },
            ..case_of("a receipt in UTF-16")
        },
        "admit/a receipt in UTF-16",
    );
    assert!(member(row("admit/a receipt in UTF-16"), "admitted").is_some());
    let refusal = outcome.expect_err("the library reads UTF-8 alone");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.to_string(),
        expanded(
            "receipt {dir}/receipt.json is not JSON: the bytes are not UTF-8 from byte 0",
            &directory
        )
    );
}

/// The decoded standard output, the decoded standard error, their joined text and the detail of each
/// of the four lines, in the order `lines` reads them, are the admission's seven reservations through
/// `room`: a refusal of each in turn is the marked fault, which names no text, and seven grants admit
/// the repeat.
#[test]
fn a_refused_reservation_is_the_marked_fault_at_each_text() {
    let refused = [
        "the decoded bytes of the raw stdout artifact",
        "the decoded bytes of the raw stderr artifact",
        "the joined raw artifacts",
        "the detail bytes of the raw stderr artifact's retained line",
        "the detail bytes of the raw stderr artifact's residual line",
        "the detail bytes of the raw stderr artifact's persisted line",
        "the detail bytes of the raw stderr artifact's controller-reset line",
    ];
    for grants in 0..=refused.len() {
        let (outcome, _) = granting(grants, || {
            admitted(&case_of("admitted CR-1"), "admit/admitted CR-1")
        });
        match refused.get(grants) {
            Some(text) => {
                let refusal = outcome.expect_err("the refused reservation ends the admission");
                assert_eq!(refusal.kind(), Kind::Fault, "{grants}");
                assert!(refusal.is_unfit(), "{grants}, {text}: {refusal:?}");
                assert_eq!(refusal.to_string(), "", "{grants}, {text}");
            }
            None => assert!(outcome.is_ok(), "{outcome:?}"),
        }
    }
}

fn under<'a>(rows: &'a Object, prefix: &str) -> Vec<(&'a str, &'a Value)> {
    rows.iter()
        .filter_map(|(name, value)| {
            let name = name
                .to_str()
                .unwrap_or_else(|| panic!("a recorded row's name is no UTF-8 text: {name:?}"));
            name.strip_prefix(prefix).map(|name| (name, value))
        })
        .collect()
}

fn recorded_rows(prefix: &str) -> Vec<(&'static str, &'static Value)> {
    let Some(Value::Object(rows)) = member(&RECORDED, "rows") else {
        panic!("the recorded document holds its rows");
    };
    let rows = under(rows, prefix);
    assert!(!rows.is_empty(), "{prefix}");
    rows
}

#[test]
#[should_panic(expected = "a recorded row's name is no UTF-8 text")]
fn a_row_name_with_a_lone_surrogate_fails_every_read_of_the_rows() {
    let mut rows = Object::new();
    rows.insert("admit/a row", Value::Null);
    let surrogate = Text::from_code_points([0x61, 0xd800]).expect("code points");
    rows.insert(surrogate, Value::Null);
    under(&rows, "lines/");
}

fn text_of(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

/// [`agrees`] and [`outcome_of`] read the member that fits the library's outcome, so a row that
/// holds both a success expectation and a `refused` expectation can pass whichever one matches the
/// result. Both helpers check `fault` only when those two members are absent.
#[test]
fn every_recorded_row_holds_one_outcome() {
    let rows = recorded_rows("");
    assert!(rows.len() > 200, "{} rows", rows.len());
    for (name, recorded) in rows {
        let held: Vec<&str> = ["admitted", "refused", "fault", "value"]
            .into_iter()
            .filter(|key| member(recorded, key).is_some())
            .collect();
        assert_eq!(held.len(), 1, "{name} holds {held:?}");
    }
}

#[test]
fn each_artifact_path_is_the_one_the_script_forms() {
    for (name, recorded) in recorded_rows("stem/") {
        let Some(Value::Array(input)) = member(recorded, "input") else {
            panic!("{name} holds its path and case");
        };
        let (path, case) = (text_of(&input[0]), text_of(&input[1]));
        let mut formed = stem(path, &artifact_name(case));
        formed.push_str(".stdout");
        assert_eq!(
            &formed,
            text_of(member(recorded, "value").expect("a value")),
            "{name}"
        );
    }
}

#[test]
fn each_case_id_gives_the_lanes_artifact_name() {
    for (name, recorded) in recorded_rows("artifact_name/") {
        let input = text_of(member(recorded, "input").expect("an input"));
        let value = text_of(member(recorded, "value").expect("a value"));
        assert_eq!(&artifact_name(input), value, "{name}");
    }
}

#[test]
fn each_text_gives_the_scripts_complete_lines() {
    for (name, recorded) in recorded_rows("complete_lines/") {
        let input = text_of(member(recorded, "input").expect("an input"));
        let found: Vec<Value> = complete_lines(input)
            .into_iter()
            .map(Value::String)
            .collect();
        let expected = member(recorded, "value").expect("a value");
        assert_eq!(
            json::line(&Value::Array(found)),
            json::line(expected),
            "{name}"
        );
    }
}

/// The outcome of a row whose value the script returned: the value written as `json.dumps` writes it,
/// or the sentence of the refusal, or `fault` for a fault.
fn outcome_of(name: &str, recorded: &Value, found: Result<Value, Refusal>, whole: Option<String>) {
    match (
        found,
        member(recorded, "value"),
        member(recorded, "refused"),
    ) {
        (Ok(value), Some(expected), _) => {
            assert_eq!(json::line(&value), json::line(expected), "{name}")
        }
        (Err(refusal), _, Some(expected)) => {
            refused_as(name, &refusal, text(expected), None, whole);
        }
        (Err(refusal), None, None) => {
            assert!(member(recorded, "fault").is_some(), "{name}");
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (found, ..) => panic!("{name}: {found:?} against the recorded {recorded:?}"),
    }
}

#[test]
fn each_row_of_lines_gives_the_scripts_lines_or_refusal() {
    for (name, recorded) in recorded_rows("lines/") {
        let input = member(recorded, "input").expect("an input");
        let field = |key| member(input, key).expect("the input holds its key");
        let Value::Object(entry) = field("entry") else {
            panic!("{name}: the entry is an object");
        };
        let injection = match text(field("label")) {
            "controller-reset" => Injection::ControllerDisable,
            _ => Injection::Sigkill,
        };
        let found = lines(
            entry,
            text_of(field("stdout")),
            text_of(field("stderr")),
            injection,
        )
        .map(|found| {
            let pair = |line: &super::Line| {
                Value::Array(vec![
                    Value::String(line.detail.clone()),
                    Value::Integer(line.position.into()),
                ])
            };
            object([
                ("retained", pair(&found.retained)),
                ("residual", pair(&found.residual)),
                ("persisted", pair(&found.persisted)),
                (injection.label(), pair(&found.injection)),
            ])
        });
        outcome_of(name, recorded, found, None);
    }
}

fn split(text: &Text) -> Vec<Text> {
    if !text.as_bytes().contains(&b'\n') {
        return Vec::new();
    }
    let (mut complete, _) = text.rpartition(b'\n');
    complete.push_str("\n");
    complete.splitlines()
}

/// The alphabet covers all four encoded widths, including a lone surrogate, so a range that started
/// or ended inside a code point would differ from its line. It holds every line break, so each ordered
/// pair of breaks stands side by side in some text.
#[test]
fn the_ranges_and_the_complete_lines_are_those_splitlines_gives_at_each_line_break() {
    let breaks: Vec<u32> = (0..=0x10_ffff)
        .filter(|&code| is_line_break(code))
        .collect();
    assert_eq!(
        breaks,
        [0xa, 0xb, 0xc, 0xd, 0x1c, 0x1d, 0x1e, 0x85, 0x2028, 0x2029]
    );
    let mut alphabet = vec![u32::from(b'a'), 0xe9, 0xd800, 0x1_f600];
    alphabet.extend(&breaks);
    let mut lined = 0;
    for length in 0..=4 {
        for number in 0..alphabet.len().pow(length) {
            let codes = (0..length)
                .map(|place| alphabet[number / alphabet.len().pow(place) % alphabet.len()]);
            let text = Text::from_code_points(codes).expect("each code point is in range");
            let found = complete_lines(&text);
            assert_eq!(found, split(&text), "{text:?}");
            let ranges: Vec<&[u8]> = complete(&text).map(|line| &text.as_bytes()[line]).collect();
            let bytes: Vec<&[u8]> = found.iter().map(Text::as_bytes).collect();
            assert_eq!(ranges, bytes, "{text:?}");
            lined += usize::from(found.len() > 1);
        }
    }
    assert!(lined > 5_000, "{lined} texts hold two lines or more");
    let ranges = |codes: &[u32]| {
        let text = Text::from_code_points(codes.iter().copied()).expect("code points in range");
        complete(&text).collect::<Vec<_>>()
    };
    // U+0085 takes two bytes and U+2028 three; the empty line between them starts behind the first.
    assert_eq!(
        ranges(&[0x61, 0x85, 0x2028, 0x62, 0xd, 0xa, 0xd, 0x63, 0xa]),
        [0..1, 3..3, 6..7, 9..9, 10..11]
    );
    assert_eq!(
        ranges(&[0x61, 0x2028, 0x85, 0x62, 0xa, 0x63]),
        [0..1, 4..4, 6..7]
    );
    // Each empty line behind a lone line feed and behind CR LF starts behind that break's last byte.
    assert_eq!(ranges(&[0xa, 0xa]), [0..0, 1..1]);
    assert_eq!(ranges(&[0xd, 0xa, 0xd, 0xa]), [0..0, 2..2]);
    assert_eq!(
        ranges(&[0x61, 0xa, 0xa, 0x62, 0xd, 0xa, 0xd, 0xa, 0x63, 0xa]),
        [0..1, 2..2, 3..4, 6..6, 8..9]
    );
}

/// The byte total detects allocation requests that exceed the range's byte length in aggregate. The
/// range `0..usize::MAX` is above a reservation's capacity limit, so `copied` returns the marked fault
/// before calling the allocator. With no reservation granted, `copied` returns the same fault for a
/// range of three bytes, and with one granted it returns the copy.
#[test]
fn a_copy_asks_for_exactly_the_bytes_of_its_range() {
    let codes = [u32::from(b'a'), 0xe9, 0xd800, 0x1_f600, u32::from(b'b')];
    let text = Text::from_code_points(codes).expect("each code point is in range");
    for (range, held) in [
        (0..11, &codes[..]),
        (1..10, &codes[1..4]),
        (3..6, &codes[2..3]),
        (0..3, &codes[..2]),
        (6..11, &codes[3..]),
        (6..6, &codes[..0]),
    ] {
        let (copy, bytes) = asked(|| copied(&text, &range));
        let held = Text::from_code_points(held.iter().copied()).expect("a part of the text");
        assert_eq!(copy.expect("the reservation is granted"), held, "{range:?}");
        assert_eq!(bytes, range.len(), "{range:?}");
    }
    let (past, bytes) = asked(|| copied(&text, &(0..usize::MAX)));
    let refusal = past.expect_err("no such allocation");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(refusal.is_unfit(), "{refusal:?}");
    assert_eq!(
        bytes, 0,
        "a count past what a vector holds asks the allocator for nothing"
    );
    let refused = granting(0, || copied(&text, &(0..3)));
    let refusal = refused.expect_err("the reservation of three bytes is refused");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(refusal.is_unfit(), "{refusal:?}");
    let granted = granting(1, || copied(&text, &(0..3)));
    assert_eq!(granted.expect("one grant"), Text::from("a\u{e9}"));
    let asked_by = |text: &str, lines: &[&str]| {
        let text = Text::from(text);
        let (found, bytes) = asked(|| complete_lines(&text));
        let lines: Vec<Text> = lines.iter().copied().map(Text::from).collect();
        assert_eq!(found, lines);
        bytes
    };
    let one = asked_by("abc\n", &["abc"]);
    assert_eq!(asked_by("abcdefghi\n", &["abcdefghi"]), one + 6);
    let two = asked_by("abc\nabcdefghi\n", &["abc", "abcdefghi"]);
    let three = asked_by("abc\nabcdefghi\nabcde\n", &["abc", "abcdefghi", "abcde"]);
    assert_eq!(
        (two, three),
        (one + 9, one + 9 + 5),
        "each further line of complete_lines takes its own bytes"
    );
}

fn lines_input(name: &str) -> (Object, Text, Text) {
    let input = member(row(name), "input").expect("an input");
    let field = |key| member(input, key).expect("the input holds its key");
    let Value::Object(entry) = field("entry") else {
        panic!("{name}: the entry is an object");
    };
    let (stdout, stderr) = (text_of(field("stdout")), text_of(field("stderr")));
    (entry.clone(), stdout.clone(), stderr.clone())
}

fn refused_under(
    grants: usize,
    entry: &Object,
    stdout: &Text,
    stderr: &Text,
) -> (Kind, bool, String) {
    let found = granting(grants, || {
        lines(entry, stdout, stderr, Injection::ControllerDisable)
    });
    let refusal = found.expect_err("the lines are refused");
    (refusal.kind(), refusal.is_unfit(), refusal.to_string())
}

/// The count of granted reservations places the marked fault among a name's checks: no grant stops the
/// first name at its detail, and one grant lets the first name reach its observed events.
#[test]
fn a_details_reservation_stands_behind_its_stream_checks_and_ahead_of_the_observed_events() {
    // The refused reservation of a name's detail is the marked fault, which names no line.
    let reserved = |_name: &str| (Kind::Fault, true, String::new());
    let refused = |sentence: &str| (Kind::Refused, false, sentence.to_owned());
    let (entry, stdout, stderr) = lines_input("lines/the lines of a repeat");
    assert_eq!(
        refused_under(0, &entry, &stdout, &stderr),
        reserved("retained")
    );
    assert_eq!(
        refused_under(1, &entry, &stdout, &stderr),
        reserved("residual")
    );
    let line = "observe: retained x\n";
    let (mut twice, mut printed) = (stderr.clone(), stdout.clone());
    twice.push_str(line);
    printed.push_str(line);
    for grants in [0, usize::MAX] {
        assert_eq!(
            refused_under(grants, &entry, &stdout, &twice),
            refused("the raw stderr artifact holds 2 retained lines, not one")
        );
        assert_eq!(
            refused_under(grants, &entry, &printed, &stderr),
            refused("the raw stdout artifact holds a retained line")
        );
    }
    for (events, shown) in [("3", "3"), ("true", "True"), ("null", "None")] {
        let mut entry = entry.clone();
        entry.insert("observed", parsed(events));
        assert_eq!(
            refused_under(0, &entry, &stdout, &stderr),
            reserved("retained")
        );
        let sentence =
            format!("the receipt's case entry holds observed events that are no list: {shown}");
        assert_eq!(
            refused_under(1, &entry, &stdout, &stderr),
            (Kind::Fault, false, sentence)
        );
    }
    let (entry, stdout, stderr) = lines_input("lines/an observed event of another detail");
    assert_eq!(
        refused_under(0, &entry, &stdout, &stderr),
        reserved("retained")
    );
    assert_eq!(
        refused_under(1, &entry, &stdout, &stderr),
        refused("the receipt records 1 retained lines, not the one the raw stderr artifact holds")
    );
}

/// `padded` writes repeat 1 of CR-1 with `blank` empty lines ahead of the four lines of its raw
/// standard error and asserts that `admit` succeeds. `padded` returns what `lines` reads from the
/// written receipt's case entry and the two raw artifacts, and the bytes that call asks of the
/// allocator.
fn padded(blank: usize) -> (Lines, usize) {
    let scratch = Scratch::new("recovery-admit");
    let mut run = Run::new("CR-1");
    run.raw = Some("\n".repeat(blank) + &printed("\n"));
    let written = write_run(&scratch.0, campaign("CR-1"), 1, &run);
    let admitted = admit(
        &stand_in,
        &MANIFEST,
        &Text::from(DIGEST),
        &package(&MANIFEST, "CR-1"),
        &Text::from(run_id("CR-1")),
        &Text::from(receipt_path(&scratch.0)),
        &Text::from(REVISION),
    );
    assert!(admitted.is_ok(), "{blank} empty lines: {admitted:?}");
    let read = |path: &Path| std::fs::read_to_string(path).expect("the file reads");
    let receipt = parsed(&read(&written.receipt));
    let cases = member(&receipt, "hardware").and_then(|section| member(section, "cases"));
    let Some(Value::Array(cases)) = cases else {
        panic!("the receipt holds its cases");
    };
    let Value::Object(entry) = &cases[0] else {
        panic!("the first case is an object");
    };
    let stdout = Text::from(read(&written.stdout));
    let stderr = Text::from(read(&written.stderr));
    let (found, bytes) = asked(|| lines(entry, &stdout, &stderr, Injection::ControllerDisable));
    (found.expect("the lines are read"), bytes)
}

#[test]
fn empty_lines_ahead_of_the_observed_lines_move_each_position_and_ask_for_no_byte_more() {
    const BLANK: usize = 100_000;
    let (near, few) = padded(0);
    let (far, many) = padded(BLANK);
    let each =
        |found: &Lines| named(found, Injection::ControllerDisable).map(|(_, line)| line.clone());
    let positions = |found: &Lines| each(found).map(|line| line.position);
    assert_eq!(positions(&near), [2, 3, 1, 0]);
    assert_eq!(positions(&far), positions(&near).map(|at| at + BLANK));
    assert_eq!(
        each(&near).map(|line| line.detail),
        each(&far).map(|line| line.detail)
    );
    assert_eq!(few, many, "the bytes `lines` asks of the allocator");
}

fn measured(entry: &Object, stdout: &Text, stderr: &Text) -> (Result<Lines, String>, usize) {
    let (found, bytes) = asked(|| lines(entry, stdout, stderr, Injection::ControllerDisable));
    (found.map_err(|refusal| refusal.to_string()), bytes)
}

/// Each arm changes the count of lines or of matches in one stream and holds the other stream and the
/// matched details, so storage that grew with either count would change the bytes asked.
#[test]
fn lines_asks_for_the_same_bytes_whatever_the_count_of_lines_or_of_matches_in_a_stream() {
    const NOISE: usize = 10_000;
    let (entry, stdout, stderr) = lines_input("lines/the lines of a repeat");
    let with = |lead: &str, text: &Text, tail: &str| {
        Text::from(format!("{lead}{}{tail}", text.to_str().expect("UTF-8")))
    };
    let (found, bytes) = measured(&entry, &stdout, &stderr);
    let found = found.expect("the lines are read");
    let noise = "noise of a test\r\n".repeat(NOISE);
    assert_eq!(
        measured(&entry, &with(&noise, &stdout, ""), &stderr),
        (Ok(found.clone()), bytes)
    );
    let mut moved = found;
    for line in [
        &mut moved.retained,
        &mut moved.residual,
        &mut moved.persisted,
        &mut moved.injection,
    ] {
        line.position += NOISE;
    }
    assert_eq!(
        measured(&entry, &stdout, &with(&noise, &stderr, "")),
        (Ok(moved), bytes)
    );
    let again = |count: usize| -> String {
        (0..count)
            .map(|at| format!("observe: retained x{at}\n"))
            .collect()
    };
    let twice = |count: usize| measured(&entry, &stdout, &with("", &stderr, &again(count)));
    let held = |count: usize| {
        Err(format!(
            "the raw stderr artifact holds {count} retained lines, not one"
        ))
    };
    let (few, few_bytes) = twice(9);
    assert_eq!(few, held(10));
    assert_eq!(twice(89), (held(90), few_bytes));
    let printed = |count: usize| measured(&entry, &with("", &stdout, &again(count)), &stderr);
    let on_stdout = Err("the raw stdout artifact holds a retained line".to_owned());
    let (one, one_bytes) = printed(1);
    assert_eq!(one, on_stdout);
    assert_eq!(printed(NOISE), (on_stdout, one_bytes));
    assert!(
        few_bytes < 1024 && one_bytes < 1024,
        "{few_bytes} and {one_bytes} bytes asked for a refusal"
    );
}

/// One counter holds the retained-event count. The counter uses fixed space as the event count
/// grows.
#[test]
fn the_events_of_one_name_are_counted_in_the_same_bytes_whatever_their_count() {
    let (entry, stdout, stderr) = lines_input("lines/three observed events of one name");
    let Some(Value::Array(events)) = entry.get("observed") else {
        panic!("the row holds its observed events");
    };
    let further = |at: usize| {
        object([
            ("kind", string("observed")),
            ("name", string("retained")),
            ("detail", string(&format!("another detail {at}"))),
        ])
    };
    let with = |count: usize| {
        let mut events = events[..4].to_vec();
        events.extend((1..count).map(further));
        let mut entry = entry.clone();
        entry.insert("observed", Value::Array(events));
        let (found, bytes) = measured(&entry, &stdout, &stderr);
        let sentence = format!(
            "the receipt records {count} retained lines, not the one the raw stderr artifact holds"
        );
        assert_eq!(found, Err(sentence));
        bytes
    };
    assert_eq!(with(10), with(99));
}

/// For a 1 MiB detail, the test allows fewer than 4096 extra bytes, ruling out a second full copy.
#[test]
fn lines_asks_for_one_copy_of_a_long_detail() {
    const LONG: usize = 1 << 20;
    let long = "x".repeat(LONG);
    let details = [
        ("controller-reset", "c"),
        ("persisted", "p"),
        ("retained", long.as_str()),
        ("residual", "r"),
    ];
    let events = details
        .iter()
        .map(|(name, detail)| object([("name", string(name)), ("detail", string(detail))]))
        .collect();
    let Value::Object(entry) = object([("observed", Value::Array(events))]) else {
        unreachable!("object builds an object");
    };
    let stderr: String = details
        .iter()
        .map(|(name, detail)| format!("observe: {name} {detail}\n"))
        .collect();
    let (found, bytes) = measured(&entry, &Text::from("\n"), &Text::from(stderr));
    let found = found.expect("the lines are read");
    assert_eq!(
        (found.retained.position, found.retained.detail),
        (2, Text::from(long))
    );
    assert!(
        (LONG..LONG + 4096).contains(&bytes),
        "{bytes} bytes asked for a detail of {LONG}"
    );
}

/// The residual line's detail is longer than 1 MiB, so a copy of that line would ask for more than
/// the bound on each call.
#[test]
fn a_witness_is_held_against_the_detail_behind_its_prefix_with_no_copy_of_the_line() {
    const LONG: usize = 1 << 20;
    let injection = Injection::ControllerDisable;
    let mut found = example_lines(injection, "r1");
    found.residual.detail = Text::from(format!("filling +0 {}", "x".repeat(LONG)));
    let persisted = found.persisted.detail.to_str().expect("UTF-8").to_owned();
    let held = |witness: &str| {
        let witness = Text::from(witness);
        let (outcome, bytes) = asked(|| carried(&found, injection, &[&witness]));
        assert!(bytes < LONG, "{witness:?}: {bytes} bytes asked");
        outcome.map_err(|refusal| (refusal.kind(), refusal.to_string()))
    };
    let lacks = |name: &str, witness: &str| {
        let sentence = format!("the {name} line does not carry the declared witness '{witness}'");
        Err((Kind::Refused, sentence))
    };
    for witness in [
        "observe: residual ",
        "observe: residual filling +0 x",
        &format!("observe: persisted {persisted}"),
        "observe: residual",
        "bserve: residual filling +1",
    ] {
        assert_eq!(held(witness), Ok(()), "{witness}");
    }
    let other = "observe: residual filling +0 y";
    assert_eq!(held(other), lacks("residual", other));
    let longer = format!("observe: persisted {persisted}1");
    assert_eq!(held(&longer), lacks("persisted", &longer));
    let last = format!("observe: persisted {}2", &persisted[..persisted.len() - 1]);
    assert_eq!(held(&last), lacks("persisted", &last));
}

/// The library reads UTF-8 alone: where the script decodes UTF-16, UTF-32 or the UTF-8 bytes of a lone
/// surrogate, the library refuses at the first byte its UTF-8 check stops at.
const READ_AS_UTF8: [(&str, &str); 3] = [
    (
        "UTF-16",
        "x is not JSON: the bytes are not UTF-8 from byte 0",
    ),
    (
        "UTF-32",
        "x is not JSON: the bytes are not UTF-8 from byte 0",
    ),
    (
        "a surrogate in UTF-8",
        "x is not JSON: the bytes are not UTF-8 from byte 1",
    ),
];

/// The byte offset in each `is not JSON: ` error includes any leading byte order mark.
const REASONED: [(&str, &str); 4] = [
    (
        "two byte order marks",
        "x is not JSON: expected a value at byte 3",
    ),
    (
        "bytes that are no UTF-8",
        "x is not JSON: the bytes are not UTF-8 from byte 7",
    ),
    ("no bytes", "x is not JSON: expected a value at byte 0"),
    (
        "1001 nested arrays",
        "x is not JSON: nesting deeper than the reader takes at byte 1000",
    ),
];

/// The interpreter's recursion limit refuses this nesting, which the library reads within
/// `json::MAX_DEPTH` levels.
const DEEPER_THAN_PYTHON: [&str; 1] = ["1000 nested arrays"];

#[test]
fn each_row_of_parse_gives_the_scripts_value_or_refusal() {
    for (name, recorded) in recorded_rows("parse/") {
        let hex = text(member(recorded, "input").expect("an input"));
        let data: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("two hex digits"))
            .collect();
        let found = parse(&data, &Text::from("x"));
        match READ_AS_UTF8.iter().find(|(row, _)| *row == name) {
            Some((_, sentence)) => {
                assert!(member(recorded, "value").is_some(), "{name}");
                let refusal = found.expect_err(name);
                assert_eq!(refusal.kind(), Kind::Refused, "{name}");
                assert_eq!(refusal.to_string(), *sentence, "{name}");
            }
            None if DEEPER_THAN_PYTHON.contains(&name) => {
                assert!(member(recorded, "refused").is_some(), "{name}");
                let value = found.expect(name);
                let nested = format!(
                    "{}{}",
                    "[".repeat(json::MAX_DEPTH),
                    "]".repeat(json::MAX_DEPTH)
                );
                assert_eq!(json::line(&value), nested, "{name}");
            }
            None => outcome_of(
                name,
                recorded,
                found.map(|value| string(&json::line(&value))),
                REASONED
                    .iter()
                    .find(|(row, _)| *row == name)
                    .map(|(_, sentence)| (*sentence).to_owned()),
            ),
        }
    }
}

fn host(section: &mut Object, instance: Value) {
    section.insert("host", object([("instance", instance)]));
}

fn further_bindings() -> Vec<Case> {
    vec![
        Case {
            manifest: |document| {
                witnesses(document).push(string("1.00s\nobserve: controller-reset "));
            },
            built: true,
            ..case_of("a declared witness across the join of the two artifacts")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| section.insert("revision", string(&"e".repeat(40))))
            },
            ..case_of("a receipt of another revision")
        },
        Case {
            build: |run| run.edit = Some(|section| start(section, "role", string("other"))),
            ..case_of("a start of another role")
        },
        Case {
            manifest: |document| witnesses(document).push(string("")),
            built: true,
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("", Value::Integer(0_u64.into()));
                });
            },
            after: |written| {
                appended(&written.stdout, b"\xff\xc3\xa9");
                appended(&written.stderr, b"\xed\xa0\x80 \xe2\x82\n");
            },
            ..case_of("an empty declared witness counted as zero over bytes outside UTF-8")
        },
        Case {
            spec: |spec| spec.insert("role", string("absent")),
            ..case_of("a role the profile lacks")
        },
        Case {
            after: |written| unreadable(&written.stderr),
            ..case_of("a raw stderr artifact whose read fails")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("host", Value::Null)),
            ..case_of("a null host")
        },
        Case {
            build: |run| run.edit = Some(|section| host(section, string(""))),
            ..case_of("an empty host instance")
        },
        Case {
            build: |run| run.edit = Some(|section| host(section, string("vol-1"))),
            ..case_of("a host instance equal to the volume")
        },
        Case {
            build: |run| run.edit = Some(|section| section.insert("platform", string(""))),
            ..case_of("an empty platform")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let mappings = Value::Array(vec![string("vol-1"), string(MAPPINGS)]);
                    entry(section).insert("mappings", mappings);
                });
            },
            ..case_of("mappings that are a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let digest = string(&"A".repeat(64));
                    mappings(section).insert("sha256", digest.clone());
                    entry(section).insert("mappings_after", digest);
                });
            },
            ..case_of("a mappings digest off its shape on both sides")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    let counts = Value::Array(vec![Value::Integer(1_u64.into())]);
                    entry(section).insert("witness_counts", counts);
                });
            },
            ..case_of("witness counts that are a list")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).remove("restoration");
                });
            },
            ..case_of("an entry without a restoration")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    for key in ["toolchain", "dependencies", "build_environment"] {
                        section.remove(key);
                    }
                });
            },
            ..case_of("a section without its build identity")
        },
    ]
}

fn ordered() -> Vec<Case> {
    vec![
        Case {
            build: |run| {
                run.episode = Some("other");
                run.edit = Some(|section| section.insert("host", object([])));
            },
            ..case_of("another episode and no host instance")
        },
        Case {
            build: |run| run.edit = Some(|section| entry(section).insert("start", Value::Null)),
            spec: |spec| {
                spec.remove("case");
            },
            ..case_of("no observer log and a package without a case")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    start(section, "profile", string("fis-read"));
                    start(section, "ordinal", Value::Integer(3_u64.into()));
                });
            },
            ..case_of("a start of another profile past the first event")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("mappings_after", string(&"b".repeat(64)));
                    section.insert("host", object([]));
                });
            },
            ..case_of("a changed mappings file and no host instance")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    mappings(section).remove("volume");
                    section.insert("host", object([]));
                });
            },
            ..case_of("no host instance and no bound volume")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    entry(section).insert("summary", Value::Array(Vec::new()));
                    counts(section).insert("observe: residual ", Value::Integer(2_u64.into()));
                });
            },
            ..case_of("a summary and a witness count off the raw artifacts")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    counts(section).insert("observe: residual ", Value::Integer(2_u64.into()));
                });
            },
            spec: |spec| spec.insert("injection", string("power-loss")),
            ..case_of("an unknown injection and a witness count off the raw artifacts")
        },
        Case {
            build: |run| {
                run.line("residual", "filling 0");
                run.line("retained", base("retained").replace("{run}", "other"));
            },
            ..case_of("a line off its shape and a retained line of another episode")
        },
        Case {
            after: |written| {
                std::fs::remove_file(&written.stdout).expect("stdout is removed");
                std::fs::remove_file(&written.stderr).expect("stderr is removed");
            },
            ..case_of("no raw artifact")
        },
        Case {
            build: |run| {
                run.credited = false;
                run.episode = Some("other");
            },
            ..case_of("an uncredited receipt of another episode")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    start(section, "ordinal", Value::Integer(3_u64.into()));
                    entry(section).insert("mappings_after", string(&"b".repeat(64)));
                });
            },
            ..case_of("a start past the first event and a changed mappings file")
        },
        Case {
            build: |run| {
                run.edit = Some(|section| {
                    mappings(section).remove("volume");
                });
            },
            after: |written| std::fs::remove_file(&written.stdout).expect("stdout is removed"),
            ..case_of("no bound volume and no raw stdout artifact")
        },
    ]
}

/// `FAULTS` maps each case name to the expected library error message when the script raises an
/// exception other than its refusal.
const FAULTS: [(&str, &str); 36] = [
    (
        "a package case of null and no raw stdout artifact",
        "the package's case is no text: None",
    ),
    (
        "a receipt that is a list",
        "the receipt has no item 'hardware': list",
    ),
    (
        "a receipt without its hardware section",
        "the receipt has no item 'hardware': dict",
    ),
    (
        "a hardware section that is a list",
        "the receipt's hardware section is no object: list",
    ),
    (
        "a section without cases",
        "the receipt's hardware section.cases is missing",
    ),
    (
        "an empty cases list",
        "the receipt's cases has no item 0: list",
    ),
    (
        "a case entry that is a number",
        "the receipt's first case is no object: 5",
    ),
    (
        "a host that is a text",
        "the receipt's host is no object: str",
    ),
    (
        "a platform that is a list",
        "the receipt's platform is no object: list",
    ),
    (
        "observed events that are null",
        "the receipt's case entry holds observed events that are no list: None",
    ),
    ("a lane that raises", "the lane cannot judge the receipt"),
    (
        "a receipt whose read fails",
        "receipt '{dir}/receipt.json' cannot be read: Input/output error",
    ),
    (
        "a raw stdout artifact whose read fails",
        "raw stdout artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stdout' cannot be read: Input/output error",
    ),
    (
        "a raw stderr artifact whose read fails",
        "raw stderr artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stderr' cannot be read: Input/output error",
    ),
    (
        "a package without a profile",
        "the package.profile is missing",
    ),
    (
        "a profile the manifest lacks",
        "the manifest's profiles has no item 'absent': dict",
    ),
    ("a package without a role", "the package.role is missing"),
    (
        "a role the profile lacks",
        "the profile's roles has no item 'absent': dict",
    ),
    ("a package without a case", "the package.case is missing"),
    (
        "a role without cases",
        "the role's cases has no item 0: list",
    ),
    (
        "a case without witnesses",
        "the package's case has no item 'witnesses': dict",
    ),
    (
        "a case without a restoration",
        "the package's case has no item 'restoration': dict",
    ),
    (
        "a declared witness that is a number",
        "a declared witness is no text: 5",
    ),
    (
        "an unknown injection",
        "the package names no known injection: 'power-loss'",
    ),
    (
        "witnesses that are a number",
        "the case's witnesses are no list: 5",
    ),
    (
        "a package case of null and a start without a case",
        "the package's case is no text: None",
    ),
    (
        "a manifest without profiles",
        "the manifest has no item 'profiles': dict",
    ),
    (
        "a manifest without platforms",
        "the manifest has no item 'platforms': dict",
    ),
    (
        "a profile without roles",
        "the package's profile has no item 'roles': dict",
    ),
    (
        "a package without an injection",
        "the package.injection is missing",
    ),
    (
        "role cases that are a text",
        "the package's case has no item 'witnesses': str",
    ),
    (
        "a list of roles read by -3",
        "the profile's roles has no item -3: list",
    ),
    (
        "a list of roles read by 2**63",
        "the profile's roles has no item 9223372036854775808: list",
    ),
    (
        "a role without its cases member",
        "the package's role has no item 'cases': dict",
    ),
    (
        "an injection of a number",
        "the package names no known injection: 5",
    ),
    (
        "an integer role over an object of roles",
        "the profile's roles has no item 0: dict",
    ),
];

/// `SENTENCES` maps each row whose recorded sentence holds the interpreter's reason to the library's
/// whole sentence.
const SENTENCES: [(&str, &str); 7] = [
    (
        "table/no stdout artifact",
        "raw stdout artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stdout' is unreadable: No such file or directory",
    ),
    (
        "table/no stderr artifact",
        "raw stderr artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stderr' is unreadable: No such file or directory",
    ),
    (
        "admit/the absent artifacts of a doubled-slash path",
        "raw stdout artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stdout' is unreadable: No such file or directory",
    ),
    (
        "admit/an absent receipt",
        "receipt '{dir}/receipt.json' is unreadable: No such file or directory",
    ),
    (
        "admit/a receipt that is no JSON",
        "receipt {dir}/receipt.json is not JSON: expected a key at byte 1",
    ),
    (
        "admit/no raw artifact",
        "raw stdout artifact '{dir}/storage-device-spdk-hardware_tests-warm_cycle-a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm.stdout' is unreadable: No such file or directory",
    ),
    (
        "admit/a receipt nested 1001 levels deep",
        "receipt {dir}/receipt.json is not JSON: nesting deeper than the reader takes at byte 1073",
    ),
];

type Call = (Value, Text, Value, Vec<Value>, Text, Text);

/// When the lane returns several reasons, `admit` refuses with `uncredited: ` and the first.
#[test]
fn the_lane_judges_the_one_receipt_under_the_manifest_digest_and_revision_once() {
    let calls = std::cell::RefCell::new(Vec::<Call>::new());
    let answer = std::cell::Cell::new(vec![Text::from("first"), Text::from("second")]);
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        calls.borrow_mut().push((
            platforms.clone(),
            name.clone(),
            profile.clone(),
            receipts.to_vec(),
            digest.clone(),
            revision.clone(),
        ));
        Ok(answer.take())
    };
    let manifest = |key: &str| member(&MANIFEST, key).expect("the manifest holds it");
    for (name, digest, revision) in [
        ("CR-1", DIGEST.to_owned(), REVISION.to_owned()),
        ("PK-1", "c".repeat(64), "d".repeat(40)),
    ] {
        let scratch = Scratch::new("recovery-admit");
        let written = write_run(&scratch.0, campaign(name), 1, &Run::new(name));
        let spec = package(&MANIFEST, name);
        let outcome = admit(
            &lane,
            &MANIFEST,
            &Text::from(digest.as_str()),
            &spec,
            &Text::from(run_id(name)),
            &Text::from(spelled(&written.receipt)),
            &Text::from(revision.as_str()),
        );
        match name {
            "CR-1" => assert_eq!(
                outcome.expect_err("the first reason refuses").to_string(),
                "uncredited: first"
            ),
            _ => assert!(outcome.is_ok(), "{outcome:?}"),
        }
        let data = std::fs::read(&written.receipt).expect("the receipt reads");
        let receipt = json::parse(std::str::from_utf8(&data).expect("UTF-8")).expect("JSON");
        let profile = text(spec.get("profile").expect("the package names its profile"));
        let expected = [(
            manifest("platforms").clone(),
            Text::from(profile),
            member(manifest("profiles"), profile)
                .expect("the profile")
                .clone(),
            vec![receipt],
            Text::from(digest.as_str()),
            Text::from(revision.as_str()),
        )];
        assert_eq!(calls.take(), expected, "{name}");
    }
}

/// The lane appends a space, which keeps the JSON value and changes the file's SHA-256 digest.
#[test]
fn the_receipt_digest_is_of_the_bytes_the_lane_judged() {
    let scratch = Scratch::new("recovery-admit");
    let written = write_run(&scratch.0, campaign("CR-1"), 1, &Run::new("CR-1"));
    let read = std::fs::read(&written.receipt).expect("the receipt reads");
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        rewrite(&written.receipt, &[read.as_slice(), b" "].concat());
        stand_in(platforms, name, profile, receipts, digest, revision)
    };
    let repeat = admit(
        &lane,
        &MANIFEST,
        &Text::from(DIGEST),
        &package(&MANIFEST, "CR-1"),
        &Text::from(run_id("CR-1")),
        &Text::from(spelled(&written.receipt)),
        &Text::from(REVISION),
    )
    .expect("the repeat is admitted");
    let first = Text::from(crate::python::hexdigest(&read));
    let rewritten = std::fs::read(&written.receipt).expect("the receipt reads");
    assert_ne!(first, Text::from(crate::python::hexdigest(&rewritten)));
    assert_eq!(*repeat.receipt_digest(), first);
    let record = Value::Object(repeat.record().clone());
    let receipt = member(&record, "receipt").expect("the record holds the receipt");
    assert_eq!(member(receipt, "sha256"), Some(&Value::String(first)));
}

/// `cased` returns a run of CR-1 under the committed manifest with the package's case set to
/// `case_id`, which names the run's raw artifacts.
fn cased(case_id: &str) -> Run {
    let mut document = MANIFEST.clone();
    let packages = at_mut(at_mut(&mut document, "packages"), "packages");
    as_object_mut(at_mut(packages, "CR-1")).insert("case", string(case_id));
    let mut run = Run::new("CR-1");
    run.document = Some(document);
    run
}

/// `write_run` refuses a case ID whose artifact name leaves its directory before it writes a file. In
/// the control arm, the write to the same `escaped` path shows that the destination is writable.
#[test]
fn the_run_builder_writes_inside_its_directory_alone() {
    let outside = Scratch::new("recovery-admit-outside");
    let escaped = outside.0.join("x.stdout");
    for (directory, case_id, writes) in [
        (
            Scratch::new("recovery-admit"),
            format!("{}/x", spelled(&outside.0)),
            false,
        ),
        (Scratch::new("recovery-admit"), "x".to_owned(), true),
    ] {
        let target = if writes { &outside.0 } else { &directory.0 };
        let run = cased(&case_id);
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            write_run(target, campaign("CR-1"), 1, &run)
        }));
        assert_eq!(built.is_ok(), writes, "{case_id}");
        assert_eq!(escaped.exists(), writes, "{case_id}");
        assert!(!directory.0.join("receipt.json").exists(), "{case_id}");
    }
}

#[test]
fn the_run_builder_refuses_each_artifact_name_that_is_no_single_name() {
    let outside = Scratch::new("recovery-admit-outside");
    let escaped = outside.0.join("x.stdout");
    let sibling = outside
        .0
        .file_name()
        .expect("a name")
        .to_str()
        .expect("UTF-8");
    for (case_id, inner) in [
        ("x/".to_owned(), false),
        ("x/".to_owned(), true),
        (format!("../{sibling}/x"), false),
        ("x\0y".to_owned(), false),
    ] {
        let directory = Scratch::new("recovery-admit");
        if inner {
            std::fs::create_dir(directory.0.join("x")).expect("the inner directory is made");
        }
        let run = cased(&case_id);
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            write_run(&directory.0, campaign("CR-1"), 1, &run)
        }));
        assert!(built.is_err(), "{case_id:?}");
        assert!(!escaped.exists(), "{case_id:?}");
        let left: Vec<_> = std::fs::read_dir(&directory.0)
            .expect("the directory lists")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(left.len(), usize::from(inner), "{case_id:?}: {left:?}");
        if inner {
            let within =
                std::fs::read_dir(directory.0.join("x")).expect("the inner directory lists");
            assert_eq!(within.count(), 0, "{case_id:?}");
        }
    }
}

thread_local! {
    static CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn counting(
    platforms: &Value,
    name: &Text,
    profile: &Value,
    receipts: &[Value],
    digest: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    CALLS.with(|calls| calls.set(calls.get() + 1));
    stand_in(platforms, name, profile, receipts, digest, revision)
}

/// A receipt nested 1,000 levels deep reaches the lane once and is admitted, where the script refuses
/// it as nested past its interpreter's recursion limit; one nested 1,001 levels deep is refused before
/// the lane, in both; the shallow control reaches the lane once in both.
#[test]
fn a_nested_receipt_reaches_the_lane_within_the_readers_depth() {
    for (name, depth, calls) in [
        ("the admitted control of the nested receipts", None, 1),
        ("a receipt nested 1000 levels deep", Some(998), 1),
        ("a receipt nested 1001 levels deep", Some(999), 0),
    ] {
        let row_name = format!("admit/{name}");
        let scratch = Scratch::new("recovery-admit");
        let written = write_run(&scratch.0, campaign("CR-1"), 1, &Run::new("CR-1"));
        if let Some(depth) = depth {
            nested(&written.receipt, depth);
        }
        held_files(&row_name, &written);
        CALLS.with(|count| count.set(0));
        let outcome = admit(
            &counting,
            &MANIFEST,
            &Text::from(DIGEST),
            &package(&MANIFEST, "CR-1"),
            &Text::from(run_id("CR-1")),
            &Text::from(spelled(&written.receipt)),
            &Text::from(REVISION),
        );
        assert_eq!(CALLS.with(std::cell::Cell::get), calls, "{name}");
        let script_calls = member(row(&row_name), "lane_calls").expect("the row counts its calls");
        let directory = spelled(&scratch.0);
        if depth == Some(998) {
            assert_eq!(script_calls, &Value::Integer(0_u64.into()), "{name}");
            assert!(member(row(&row_name), "refused").is_some(), "{name}");
            let repeat = outcome.expect("the library reads the receipt");
            let data = std::fs::read(&written.receipt).expect("the receipt reads");
            let first = Text::from(crate::python::hexdigest(&data));
            assert_eq!(*repeat.receipt_digest(), first, "{name}");
        } else {
            assert_eq!(script_calls, &Value::Integer(calls.into()), "{name}");
            checked(name, &outcome, &directory);
        }
    }
}

#[test]
fn a_code_point_of_a_text_is_read_by_its_index_from_either_end() {
    let value = string("a\u{e9}\u{20ac}");
    for (index, expected) in [
        ("0", Some("a")),
        ("1", Some("\u{e9}")),
        ("2", Some("\u{20ac}")),
        ("-1", Some("\u{20ac}")),
        ("-3", Some("a")),
        ("3", None),
        ("-4", None),
    ] {
        let found = super::subscript(&value, &parsed(index), "the text");
        match expected {
            Some(expected) => assert_eq!(
                found.expect(index).into_owned(),
                string(expected),
                "{index}"
            ),
            None => assert_eq!(found.expect_err(index).kind(), Kind::Fault, "{index}"),
        }
    }
}

#[test]
fn an_assembly_fills_exactly_the_space_its_sizing_reserved() {
    for (first, second, joined) in [
        (
            &[][..],
            &["x"][..],
            Err("the pieces outgrow their reserved 0 bytes"),
        ),
        (
            &["x"][..],
            &["x", "y"][..],
            Err("the pieces outgrow their reserved 1 bytes"),
        ),
        (
            &["xy"][..],
            &["x"][..],
            Err("the pieces fill 1 of their reserved 2 bytes"),
        ),
        (&["x", "y"][..], &["x", "y"][..], Ok("xy")),
    ] {
        let calls = std::cell::Cell::new(0);
        let pieces = || {
            calls.set(calls.get() + 1);
            let pieces = if calls.get() == 1 { first } else { second };
            pieces.iter().copied()
        };
        let found = super::assembled(pieces, "the pieces");
        let found = found.map_err(|refusal| (refusal.kind(), refusal.to_string()));
        let joined = joined
            .map(str::to_owned)
            .map_err(|sentence: &str| (Kind::Fault, sentence.to_owned()));
        assert_eq!(found, joined);
    }
}

/// A copy of 8,192 bytes and a join of pieces of 8,192 bytes under a limit below that room: the one
/// request of each is its text's room, the limit refuses it, and each returns the marked fault with
/// nothing more asked, no sentence among it. Under a limit of 0 the same holds, so no request
/// stands ahead of the refused one or behind it.
#[test]
fn a_text_whose_room_the_allocator_refuses_is_the_marked_fault_and_asks_no_more() {
    const BYTES: usize = 8192;
    let text = Text::from("x".repeat(BYTES));
    let whole = "y".repeat(BYTES / 2);
    for limit in [4096, 0] {
        let ((copy, turned_back), bytes) =
            limited(limit, || asked(|| refusals(|| copied(&text, &(0..BYTES)))));
        let refusal = copy.expect_err("the copy finds no room");
        assert!(refusal.is_unfit(), "{limit}: {refusal:?}");
        assert_eq!(turned_back, 1, "{limit}: requests the limit refused");
        assert_eq!(bytes, BYTES, "{limit}: bytes asked");
        let pieces = || [whole.as_str(), whole.as_str()].into_iter();
        let ((joined, turned_back), bytes) = limited(limit, || {
            asked(|| refusals(|| super::assembled(pieces, "the pieces")))
        });
        let refusal = joined.expect_err("the join finds no room");
        assert!(refusal.is_unfit(), "{limit}: {refusal:?}");
        assert_eq!(turned_back, 1, "{limit}: requests the limit refused");
        assert_eq!(bytes, BYTES, "{limit}: bytes asked");
    }
}

/// The decoded artifacts and their joined text each fill the capacity reserved for them: a
/// replacement character takes three bytes, stripping removes each end's white space, and the join
/// adds one line feed. Each length here is below 8 bytes, the least capacity a growing `Vec<u8>`
/// takes, so a reservation that fell short would leave a capacity of 8 or more. Each call asks the
/// allocator for the bytes of its text alone, so a copy made beside the reservation would show.
#[test]
fn each_decoded_text_fills_the_capacity_reserved_for_it() {
    for (raw, decoded) in [
        (&b"a\xffb"[..], "a\u{fffd}b"),
        (b" x\xff ", " x\u{fffd} "),
        (b"\xff\xfe", "\u{fffd}\u{fffd}"),
        (b"abc", "abc"),
        ("a\u{e9}\u{20ac}".as_bytes(), "a\u{e9}\u{20ac}"),
    ] {
        let (found, bytes) = asked(|| super::lossy(raw, "the raw bytes"));
        let found = found.expect("the reservation is granted");
        assert_eq!(found, String::from_utf8_lossy(raw), "{raw:?}");
        assert_eq!(found, decoded, "{raw:?}");
        assert_eq!(found.capacity(), found.len(), "{raw:?}");
        assert_eq!(bytes, decoded.len(), "{raw:?}");
    }
    let (joined, bytes) = asked(|| super::output(" x\u{fffd} ", "\ty\n"));
    let joined = joined.expect("the reservation is granted");
    assert_eq!(joined, "x\u{fffd}\ny");
    assert_eq!((joined.len(), joined.capacity(), bytes), (6, 6, 6));
}

#[test]
fn the_reads_of_both_artifacts_run_ahead_of_the_reservations() {
    let name = "table/no stderr artifact";
    let case = Case {
        after: |written| std::fs::remove_file(&written.stderr).expect("stderr is removed"),
        ..case_of("no stderr artifact")
    };
    let (outcome, directory) = granting(0, || admitted(&case, name));
    agrees(name, &outcome, &directory);
}

#[test]
fn an_admission_opens_each_of_its_three_files_once() {
    let scratch = Scratch::new("recovery-admit");
    let written = write_run(&scratch.0, campaign("CR-1"), 1, &Run::new("CR-1"));
    let spec = package(&MANIFEST, "CR-1");
    let case_id = text(spec.get("case").expect("the package names its case"));
    let recorded = format!("artifact_name/{}", json::line(&string(case_id)));
    let stem = text(member(row(&recorded), "value").expect("the row holds the name"));
    let mut opens = Opens::own(&scratch.0);
    let outcome = admit(
        &stand_in,
        &MANIFEST,
        &Text::from(DIGEST),
        &spec,
        &Text::from(run_id("CR-1")),
        &Text::from(spelled(&written.receipt)),
        &Text::from(REVISION),
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    let expected = [
        "receipt.json".to_owned(),
        format!("{stem}.stdout"),
        format!("{stem}.stderr"),
    ];
    assert_eq!(opens.opened(), expected);
}
