//! The custody marker: its line for the arming, for each doubt of a final marker and for a case in
//! doubt alone, a write that fails, and its removal in each state the marker can be in. Each line,
//! each section's `quarantine` and each directory's entries are those the marker's rules give.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use kestrike_tools::fis_controller::{
    Binding, Failure, Marker, Moment, Opening, Progress, Section, Template, Unremoved,
    check_operator, least_latency,
};
use kestrike_tools::host_stop::{Delivered, Disk, Record};
use kestrike_tools::json::{self, Integer, Text, Value};

use crate::fis_support::steps::Steps;
use crate::fis_support::{Scratch, listing, operator, profile, profiles, value};

const BOOT: &str = "0123abcd-0123-4567-89ab-0123456789ab";
const AFTER: &str = "after the episode";

/// Each marker's line, by row.
const LINES: &[(&str, &str)] = &[
    (
        "armed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (armed before the template's creation): experiment the unlisted start tagged start-T, template tagged request=template-R, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "armed-started",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (armed): experiment EXP1, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "armed-unbooted",
        r#"{"boot": null, "custody": "the FIS fault's end is unconfirmed (armed before the template's creation): experiment the unlisted start tagged start-T, template tagged request=template-R, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "beside-nothing",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "beside-requested",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged start-T, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "beside-start-unconfirmed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged start-T, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "beside-unbound",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged start-T, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "beside-unconfirmed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment EXP3, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "during-custody-alone",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the case's custody is unknown (armed): killed", "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "experiments-object",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment EXPA, EXPB, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "experiments-text",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment A, B, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-binding",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment EXP1, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-custody-alone",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the case's custody is unknown (after the episode): the lane was killed; its case may still hold the devices", "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-custody-and-fault",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment EXP1, template tagged request=None, start token start-T; the case's custody is unknown (after the episode): killed", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-everything",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=template-R lists none; the experiments of the deleted FIS template tmpl-1 are unconfirmed (after the episode): a listing failed; list the experiments under the template's ID and confirm each ended with the volume restored; the FIS fault's end is unconfirmed (after the episode): experiment EXP1, EXP3, the unlisted start tagged start-T, template tmpl-1, start token start-T; the case's custody is unknown (after the episode): the lane was killed", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-fault",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment EXP1, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-lost-creation",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tagged request=template-R may remain and admits starts (after the episode); delete it or confirm the tag request=template-R lists none", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-lost-gone",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged start-T, template tagged request=template-R, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-restored",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-retained",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-start-token-missing",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged None, template tagged request=None, start token None", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-start-unconfirmed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment the unlisted start tagged start-T, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-template-experiments",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the experiments of the deleted FIS template tmpl-2 are unconfirmed (after the episode): ['EXP2', 'EXP3']; list the experiments under the template's ID and confirm each ended with the volume restored", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-template-unconfirmed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tagged request=template-U may remain and admits starts (after the episode); delete it or confirm the tag request=template-U lists none", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-terminal",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment EXP3, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-unbound",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment EXP1, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-unconfirmed",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment EXP1, EXP3, EXP4, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-unconfirmed-own",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS fault's end is unconfirmed (after the episode): experiment EXP3, EXP1, template tagged request=None, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
    (
        "final-unrestored",
        r#"{"boot": "0123abcd-0123-4567-89ab-0123456789ab", "custody": "the FIS template tmpl-1 may remain and admits starts (after the episode); delete it or confirm the tag request=None lists none; the FIS fault's end is unconfirmed (after the episode): experiment EXP1, template tmpl-1, start token start-T", "durable": true, "episode": "e1", "pgid": null, "profile": "p", "role": "r"}"#,
    ),
];

fn text(value: &str) -> Text {
    Text::from(value)
}

fn string(value: &str) -> Value {
    Value::String(text(value))
}

fn list(items: &[&str]) -> Value {
    Value::Array(items.iter().map(|item| string(item)).collect())
}

/// A section as an episode's phases leave it: the start's and the template's tokens, then `members`.
fn section(members: &[(&str, Value)]) -> Section {
    let mut section = Section::new(Opening {
        profile: text("fis-read-latency"),
        episode: text("e1"),
        action: string("aws:ebs:volume-io-latency"),
        attachment: string("single"),
        targets: list(&["vol-1"]),
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    });
    for (key, value) in [
        ("start_token", string("start-T")),
        ("template_token", string("template-R")),
    ]
    .into_iter()
    .chain(members.iter().cloned())
    {
        if key == "unbound_targets" {
            unbind(&mut section, &value);
        } else {
            section.insert(key, value).expect("the key is the caller's");
        }
    }
    section
}

/// Records `targets` as `unbound_targets` through the key's one writer: a binding that compares an
/// experiment holding those targets and nothing else with the base contract's template.
pub(super) fn unbind(section: &mut Section, targets: &Value) {
    let contract = check_operator(&operator("2")).expect("the base contract is admitted");
    let profile = profile("fis-read-latency");
    let (name, episode) = (text("fis-read-latency"), text("e1"));
    let template = Template::new(&contract, &profile, &name, &episode);
    let least = least_latency(&profiles()).expect("the checked-in file holds the default");
    let experiment = value(&format!(
        r#"{{"targets": {{"Volumes": {{"resourceArns": {}}}}}}}"#,
        json::line(targets)
    ));
    assert!(Binding::new().unbound(section, &template, &least, &experiment));
}

/// One row: the note, the creation request's tag, the moment, whether the boot identity reads, the
/// episode and the section.
struct Row {
    note: &'static str,
    request: Option<&'static str>,
    moment: Moment,
    booted: bool,
    episode: Progress,
    section: Section,
}

fn row(name: &str) -> Row {
    let during = |note, request, members: &[(&str, Value)]| Row {
        note,
        request,
        moment: Moment::During,
        booted: true,
        episode: Progress::default(),
        section: section(members),
    };
    let fault = ("fault_end_unconfirmed", Value::Bool(true));
    let own = ("experiment_id", string("EXP1"));
    let retained = ("template_retained", string("tmpl-1"));
    let last = |episode: Progress, members: &[(&str, Value)]| Row {
        note: AFTER,
        request: None,
        moment: Moment::Final,
        booted: true,
        episode,
        section: section(members),
    };
    let started = Progress {
        experiment_id: Some(text("EXP1")),
        ..Progress::default()
    };
    let lost = Progress {
        lost_creation: Some(text("template-R")),
        ..Progress::default()
    };
    match name {
        "armed" => during(
            "armed before the template's creation",
            Some("template-R"),
            &[],
        ),
        "armed-unbooted" => Row {
            booted: false,
            ..during(
                "armed before the template's creation",
                Some("template-R"),
                &[],
            )
        },
        "armed-started" => Row {
            episode: started,
            ..during("armed", None, &[own])
        },
        "final-fault" => last(Progress::default(), &[fault, own]),
        "final-retained" => last(Progress::default(), &[fault, retained, own]),
        "final-lost-creation" => last(lost, &[fault]),
        "final-lost-gone" => last(
            Progress {
                template_gone: true,
                ..lost
            },
            &[fault],
        ),
        "final-template-experiments" => last(
            Progress::default(),
            &[
                fault,
                ("template_id", string("tmpl-2")),
                ("template_experiments_unconfirmed", list(&["EXP2", "EXP3"])),
                own,
            ],
        ),
        "final-unconfirmed" => last(
            started,
            &[
                fault,
                ("unconfirmed_experiments", list(&["EXP3", "EXP4"])),
                own,
            ],
        ),
        "final-unconfirmed-own" => last(
            started,
            &[fault, ("unconfirmed_experiments", list(&["EXP3", "EXP1"]))],
        ),
        "final-terminal" => last(
            Progress {
                terminal: true,
                ..started
            },
            &[fault, ("unconfirmed_experiments", list(&["EXP3"])), own],
        ),
        "final-start-unconfirmed" => last(
            Progress::default(),
            &[fault, ("start_unconfirmed", string("no listing answered"))],
        ),
        "final-unbound" => last(
            Progress::default(),
            &[fault, ("unbound_targets", list(&["arn"])), retained, own],
        ),
        "final-binding" => last(
            Progress::default(),
            &[
                fault,
                ("binding_unconfirmed", string("never read")),
                retained,
                own,
            ],
        ),
        "final-unrestored" | "final-restored" => last(
            Progress {
                requested: true,
                restoration: Some(name == "final-restored"),
                ..Progress::default()
            },
            &[fault, retained, own],
        ),
        "final-template-unconfirmed" => last(
            lost,
            &[fault, ("template_unconfirmed", string("template-U"))],
        ),
        "final-everything" => last(
            Progress {
                experiment_id: Some(text("EXP1")),
                lost_creation: Some(text("template-R")),
                requested: true,
                ..Progress::default()
            },
            &[
                fault,
                retained,
                (
                    "template_experiments_unconfirmed",
                    string("a listing failed"),
                ),
                ("unconfirmed_experiments", list(&["EXP3"])),
                ("start_unconfirmed", string("lost")),
                ("custody_unknown", string("the lane was killed")),
            ],
        ),
        "final-custody-alone" => last(
            Progress {
                terminal: true,
                ..started
            },
            &[
                (
                    "custody_unknown",
                    string("the lane was killed; its case may still hold the devices"),
                ),
                own,
            ],
        ),
        "during-custody-alone" => during("armed", None, &[("custody_unknown", string("killed"))]),
        "final-custody-and-fault" => last(
            Progress::default(),
            &[fault, ("custody_unknown", string("killed")), own],
        ),
        "beside-unconfirmed" => last(
            Progress {
                terminal: true,
                ..started
            },
            &[
                fault,
                retained,
                ("unconfirmed_experiments", list(&["EXP3"])),
            ],
        ),
        "beside-start-unconfirmed" => last(
            Progress::default(),
            &[fault, retained, ("start_unconfirmed", string("lost"))],
        ),
        "beside-unbound" => last(
            Progress::default(),
            &[fault, retained, ("unbound_targets", list(&[]))],
        ),
        "beside-requested" => last(
            Progress {
                requested: true,
                ..Progress::default()
            },
            &[fault, retained],
        ),
        "beside-nothing" => last(Progress::default(), &[fault, retained]),
        "experiments-object" => {
            let mut experiments = kestrike_tools::json::Object::new();
            experiments.insert("EXPA", Value::Integer(Integer::from(1u64)));
            experiments.insert("EXPB", Value::Integer(Integer::from(2u64)));
            last(
                Progress::default(),
                &[
                    fault,
                    retained,
                    ("unconfirmed_experiments", Value::Object(experiments)),
                ],
            )
        }
        "experiments-text" => last(
            Progress::default(),
            &[fault, retained, ("unconfirmed_experiments", string("AB"))],
        ),
        "final-start-token-missing" => {
            last(Progress::default(), &[fault, ("start_token", Value::Null)])
        }
        other => panic!("{other} is a row"),
    }
}

fn marker(custody: &Path, boot: PathBuf) -> Marker {
    Marker::new(
        custody.as_os_str(),
        OsStr::new("e1"),
        text("p"),
        text("r"),
        boot,
    )
}

/// The boot identity's file of a scratch directory, or a path where none stands.
fn boot(scratch: &Scratch, booted: bool) -> PathBuf {
    let path = scratch
        .path()
        .join(if booted { "boot_id" } else { "no-boot-id" });
    if booted {
        fs::write(&path, format!("{BOOT}\n")).expect("the boot identity is written");
    }
    path
}

/// Each marker's line names its doubts: the arming names the start by its token and the template by
/// its request tag; a final marker names each doubt apart, the fault's own as its last; a case in
/// doubt alone is not durable; and the section's `quarantine` names the marker once it stands.
#[test]
fn each_marker_names_its_doubts_in_its_line() {
    let scratch = Scratch::new("marker-lines");
    for (name, line) in LINES {
        let Row {
            note,
            request,
            moment,
            booted,
            episode,
            mut section,
        } = row(name);
        let custody = scratch.path().join(format!("custody-{name}"));
        let marker = marker(&custody, boot(&scratch, booted));
        let request = request.map(text);
        marker
            .write(
                &Disk,
                &mut Record::new(&Delivered::new()),
                &mut section,
                &episode,
                note,
                request.as_ref(),
                moment,
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let written = fs::read_to_string(marker.path()).expect("the marker reads");
        assert_eq!(written, format!("{line}\n"), "{name}");
        let shown = scratch.filled(&format!("<d>/custody-{name}/fis-e1.json"));
        assert_eq!(
            section.get("quarantine"),
            Some(&Value::String(text(&shown))),
            "{name}"
        );
        assert_eq!(
            listing(&custody),
            ["fis-e1.json"],
            "{name}: no partial stays"
        );
    }
}

/// A marker's write that fails returns the system's error and leaves the section without
/// `quarantine`: a link at the name is `ELOOP` and its target stays, and a directory at the name
/// fails the rename. The same episode with nothing at the name writes its marker.
#[test]
fn a_marker_that_cannot_be_written_returns_its_error_and_records_nothing() {
    // The scratch directory's name holds a single quote, so each error's quoted path stands
    // between double quotes.
    let scratch = Scratch::new("marker's-refused");
    let linked = scratch.path().join("custody-linked");
    fs::create_dir(&linked).expect("the directory is made");
    fs::write(linked.join("elsewhere"), "kept").expect("the target is written");
    symlink(linked.join("elsewhere"), linked.join("fis-e1.json")).expect("the link is made");
    let blocked = scratch.path().join("custody-directory");
    fs::create_dir_all(blocked.join("fis-e1.json")).expect("the directory is made");
    let free = scratch.path().join("custody-free");
    for (custody, error) in [
        (
            &linked,
            Some("[Errno 40] Too many levels of symbolic links: '<d>/custody-linked/fis-e1.json'"),
        ),
        (
            &blocked,
            Some(
                "[Errno 21] Is a directory: '<d>/custody-directory/fis-e1.json.partial' -> \
                 '<d>/custody-directory/fis-e1.json'",
            ),
        ),
        (&free, None),
    ] {
        let Row {
            note,
            episode,
            mut section,
            ..
        } = row("armed");
        let result = marker(custody, boot(&scratch, true)).write(
            &Disk,
            &mut Record::new(&Delivered::new()),
            &mut section,
            &episode,
            note,
            Some(&text("template-R")),
            Moment::During,
        );
        match error {
            Some(error) => {
                let Err(Failure::System(got)) = result else {
                    panic!("{result:?} is a system error");
                };
                assert_eq!(got.to_string(), scratch.filled(error));
                assert!(!section.contains("quarantine"), "nothing is recorded");
            }
            None => {
                assert_eq!(result, Ok(()));
                assert!(section.contains("quarantine"), "the control records it");
            }
        }
    }
    assert_eq!(
        fs::read_to_string(linked.join("elsewhere")).expect("reads"),
        "kept"
    );
}

/// An experiment to name that is no text is refused before anything is written.
#[test]
fn an_experiment_that_is_no_text_is_refused_before_the_write() {
    let scratch = Scratch::new("marker-unnamed");
    for (value, refused) in [
        (
            Value::Array(vec![Value::Integer(Integer::from(7u64))]),
            true,
        ),
        (Value::Integer(Integer::from(7u64)), true),
        (list(&["EXP7"]), false),
    ] {
        let custody = scratch.path().join(format!("custody-{refused}"));
        let Row {
            note,
            episode,
            mut section,
            ..
        } = row("final-fault");
        section
            .insert("unconfirmed_experiments", value)
            .expect("the key is the caller's");
        let result = marker(&custody, boot(&scratch, true)).write(
            &Disk,
            &mut Record::new(&Delivered::new()),
            &mut section,
            &episode,
            note,
            None,
            Moment::Final,
        );
        assert_eq!(matches!(result, Err(Failure::Unreadable(_))), refused);
        assert_eq!(custody.exists(), !refused, "a refusal writes nothing");
    }
}

/// Whether the host stays released, the section's `quarantine` and the directory's entries.
type Left = (bool, String, Vec<String>);

fn left(released: bool, quarantine: impl Into<String>, names: &[&str]) -> Left {
    (
        released,
        quarantine.into(),
        names.iter().map(|name| (*name).to_owned()).collect(),
    )
}

/// The removal's outcome for the episode: a removal's error leaves the section as it was, which this
/// asserts, and the episode then records that the marker stays. Returns that outcome and the count
/// of directories synced.
fn removal(directory: &Path, marker: &Marker, files: &Steps) -> (Left, usize) {
    let mut section = section(&[]);
    section
        .insert("quarantine", Value::String(marker.shown().clone()))
        .expect("quarantine is the caller's");
    let released = match marker.remove(files, &mut section) {
        Ok(()) => true,
        Err(Unremoved::Removal(error)) => {
            assert_eq!(
                section.get("quarantine"),
                Some(&Value::String(marker.shown().clone())),
                "a failed removal leaves the section as it was"
            );
            let stays = format!("{} stays: {error}", marker.shown());
            section
                .insert("quarantine", Value::String(text(&stays)))
                .expect("quarantine is the caller's");
            false
        }
        Err(Unremoved::Check(error)) => panic!("the check fails: {error}"),
    };
    let quarantine = match section.get("quarantine") {
        Some(Value::String(text)) => text.to_string(),
        None => "<absent>".to_owned(),
        other => panic!("{other:?} is a quarantine"),
    };
    ((released, quarantine, listing(directory)), files.syncs())
}

const BOOTED: &str = "{\"boot\": \"0123abcd-0123-4567-89ab-0123456789ab\", \"custody\": \"x\", \"episode\": \
                      \"e1\", \"pgid\": null, \"profile\": \"p\", \"role\": \"r\"}\n";

/// What a removal row plants under the marker's directory before the removal.
type Plant = fn(&Path, &Path);

/// The removal in each state the marker can be in: an absent marker is no step, with no directory
/// synced, and keeps `quarantine`; an armed, a final durable and a boot-scoped marker, a link to a
/// file and a link to nothing are unlinked, the directory synced once, the link's target kept, and
/// `quarantine` dropped; a partial file of a killed write stays beside them; a directory at the name
/// fails the unlink, and a failed sync of the directory returns after the unlink stood, each with
/// the section untouched for the episode to record that the marker stays.
#[test]
fn a_marker_is_removed_in_each_state_it_can_stand_in() {
    // The scratch directory's name holds a single quote, so each error's quoted path stands
    // between double quotes.
    let scratch = Scratch::new("marker's-removal");
    let armed: Plant = |_, path| fs::write(path, format!("{}\n", line("armed"))).expect("written");
    let durable: Plant =
        |_, path| fs::write(path, format!("{}\n", line("final-fault"))).expect("written");
    let booted: Plant = |_, path| fs::write(path, BOOTED).expect("written");
    let linked: Plant = |directory, path| {
        fs::write(directory.join("elsewhere"), "kept").expect("written");
        symlink(directory.join("elsewhere"), path).expect("linked");
    };
    let dangling: Plant =
        |directory, path| symlink(directory.join("nowhere"), path).expect("linked");
    let partial: Plant = |directory, path| {
        fs::write(path, format!("{}\n", line("final-fault"))).expect("written");
        fs::write(directory.join("fis-e1.json.partial"), "{").expect("written");
    };
    let partial_alone: Plant =
        |directory, _| fs::write(directory.join("fis-e1.json.partial"), "{").expect("written");
    let blocked: Plant = |_, path| {
        fs::create_dir(path).expect("made");
        fs::write(path.join("inner"), "x").expect("written");
    };
    let nothing: Plant = |_, _| {};
    let shown = |name: &str| scratch.filled(&format!("<d>/remove-{name}/fis-e1.json"));
    let rows: [(&str, Plant, bool, Left, usize); 10] = [
        (
            "absent",
            nothing,
            false,
            left(true, shown("absent"), &[]),
            0,
        ),
        ("armed", armed, false, left(true, "<absent>", &[]), 1),
        (
            "final-durable",
            durable,
            false,
            left(true, "<absent>", &[]),
            1,
        ),
        ("final-boot", booted, false, left(true, "<absent>", &[]), 1),
        (
            "link",
            linked,
            false,
            left(true, "<absent>", &["elsewhere"]),
            1,
        ),
        ("dangling", dangling, false, left(true, "<absent>", &[]), 1),
        (
            "partial",
            partial,
            false,
            left(true, "<absent>", &["fis-e1.json.partial"]),
            1,
        ),
        (
            "partial-alone",
            partial_alone,
            false,
            left(true, shown("partial-alone"), &["fis-e1.json.partial"]),
            0,
        ),
        (
            "directory",
            blocked,
            false,
            left(
                false,
                scratch.filled(
                    "<d>/remove-directory/fis-e1.json stays: [Errno 21] Is a directory: \
                     '<d>/remove-directory/fis-e1.json'",
                ),
                &["fis-e1.json/"],
            ),
            0,
        ),
        (
            "sync",
            durable,
            true,
            left(
                false,
                format!("{} stays: [Errno 5] Input/output error", shown("sync")),
                &[],
            ),
            1,
        ),
    ];
    for (name, plant, failing_sync, want, opened) in rows {
        let directory = scratch.path().join(format!("remove-{name}"));
        fs::create_dir(&directory).expect("the directory is made");
        let marker = marker(&directory, directory.join("boot_id"));
        plant(&directory, marker.path());
        let files = Steps {
            directory_sync: failing_sync.then(|| directory.clone()),
            at_sync: Some(marker.path().to_path_buf()),
            ..Steps::default()
        };
        let (got, synced) = removal(&directory, &marker, &files);
        assert_eq!(got, want, "{name}");
        assert_eq!(synced, opened, "{name}: the directories synced");
        assert_eq!(
            *files.stood_at_sync.borrow(),
            vec![false; opened],
            "{name}: the name was empty at each sync of the directory"
        );
    }
}

/// A check of the name that fails other than by an absence is the check's error, before any
/// removal: the marker stays and the section is unchanged. Control: the same marker with the check
/// succeeding is removed.
#[test]
fn a_failed_check_of_the_marker_removes_nothing() {
    let scratch = Scratch::new("marker-check");
    for failing in [true, false] {
        let directory = scratch.path().join(format!("check-{failing}"));
        fs::create_dir(&directory).expect("the directory is made");
        let marker = marker(&directory, directory.join("boot_id"));
        let files = Steps {
            lstat: failing.then(|| marker.path().to_path_buf()),
            ..Steps::default()
        };
        symlink(directory.join("nowhere"), marker.path()).expect("linked");
        let mut section = section(&[("quarantine", Value::String(marker.shown().clone()))]);
        let removed = marker.remove(&files, &mut section);
        if failing {
            let Err(Unremoved::Check(error)) = removed else {
                panic!("{removed:?} is the check's error");
            };
            assert_eq!(
                error.to_string(),
                scratch.filled("[Errno 13] Permission denied: '<d>/check-true/fis-e1.json'")
            );
            assert_eq!(
                section.get("quarantine"),
                Some(&Value::String(marker.shown().clone())),
                "the section is unchanged"
            );
            assert_eq!(listing(&directory), ["fis-e1.json@"], "the marker stays");
        } else {
            assert_eq!(removed, Ok(()));
            assert!(listing(&directory).is_empty(), "the control removes it");
        }
    }
}

/// The line `LINES` records for the row `name`.
fn line(name: &str) -> &'static str {
    LINES
        .iter()
        .find_map(|(row, line)| (*row == name).then_some(*line))
        .unwrap_or_else(|| panic!("{name} is a row of LINES"))
}

/// The line the locked row prints where the runner searches a directory of mode 000.
const SEARCHED: &str = "skipped: the row of a link into a directory of mode 000 needs a runner that the mode bars, and this runner searches it";

/// A link at the marker's name into a directory the run cannot search fails the check of what stands
/// there, followed, before any removal: the link stays. Control: the same link into a directory it
/// can search is removed. A lookup of an absent name in the closed directory tells the two runners
/// apart: one the mode bars reads `EACCES`, and one that searches every directory, as root does,
/// reads `ENOENT`. Such a runner makes no assertion on the locked row and prints [`SEARCHED`], so
/// the failed check of a followed link stays without a case there.
#[test]
fn a_link_into_an_unsearchable_directory_fails_the_check() {
    let scratch = Scratch::new("marker-locked");
    for locked in [true, false] {
        let directory = scratch.path().join(format!("locked-{locked}"));
        let closed = directory.join("closed");
        fs::create_dir_all(&closed).expect("the directories are made");
        let marker = marker(&directory, directory.join("boot_id"));
        symlink(closed.join("x"), marker.path()).expect("linked");
        let mode = if locked { 0o000 } else { 0o755 };
        fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).expect("the mode is set");
        let probe = fs::symlink_metadata(closed.join("x"))
            .expect_err("the closed directory holds no entry")
            .raw_os_error();
        let mut section = section(&[("quarantine", Value::String(marker.shown().clone()))]);
        let removed = marker.remove(&Steps::default(), &mut section);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o755)).expect("the mode is set");
        match (locked, probe) {
            (true, Some(libc::EACCES)) => {
                let Err(Unremoved::Check(error)) = removed else {
                    panic!("{removed:?} is the check's error");
                };
                assert_eq!(
                    error.to_string(),
                    scratch.filled("[Errno 13] Permission denied: '<d>/locked-true/fis-e1.json'")
                );
                assert_eq!(
                    listing(&directory),
                    ["closed/", "fis-e1.json@"],
                    "the link stays"
                );
            }
            (true, Some(libc::ENOENT)) => println!("{SEARCHED}"),
            (false, Some(libc::ENOENT)) => {
                assert_eq!(removed, Ok(()));
                assert_eq!(
                    listing(&directory),
                    ["closed/"],
                    "the control removes the link"
                );
            }
            other => panic!("the lookup in the closed directory gave {other:?}"),
        }
    }
}

/// A final marker whose directory's sync fails after the rename returns the sync's error with the
/// section unchanged, while the new line stands whole at the name. Control: the same write with the
/// sync passing records `quarantine`.
#[test]
fn a_final_marker_whose_sync_fails_stands_unrecorded() {
    let scratch = Scratch::new("marker-sync");
    for failing in [true, false] {
        let custody = scratch.path().join(format!("custody-{failing}"));
        fs::create_dir(&custody).expect("the directory is made");
        let marker = marker(&custody, boot(&scratch, true));
        fs::write(marker.path(), format!("{}\n", line("armed"))).expect("the armed marker stands");
        let Row {
            note,
            moment,
            episode: progress,
            mut section,
            ..
        } = row("final-fault");
        let before = section.clone();
        let files = Steps {
            directory_sync: failing.then(|| custody.clone()),
            at_sync: Some(marker.path().to_path_buf()),
            ..Steps::default()
        };
        let written = marker.write(
            &files,
            &mut Record::new(&Delivered::new()),
            &mut section,
            &progress,
            note,
            None,
            moment,
        );
        assert_eq!(
            fs::read_to_string(marker.path()).expect("reads"),
            format!("{}\n", line("final-fault")),
            "the final line stands"
        );
        assert_eq!(
            *files.seen_at_sync.borrow(),
            [Some(format!("{}\n", line("final-fault")).into_bytes())],
            "the final line stood at the name when the directory was synced"
        );
        if failing {
            let Err(Failure::System(error)) = written else {
                panic!("{written:?} is a system error");
            };
            assert_eq!(error.to_string(), "[Errno 5] Input/output error");
            assert_eq!(section, before, "the section is unchanged");
        } else {
            assert_eq!(written, Ok(()));
            assert!(section.contains("quarantine"), "the control records it");
        }
    }
}

/// The marker's path is the pure form of `<custody>/fis-<episode>.json`: `./custody//` gives
/// `custody/fis-e1.json`.
#[test]
fn the_marker_s_path_is_pure() {
    let marker = Marker::new(
        OsStr::new("./custody//"),
        OsStr::new("e1"),
        text("p"),
        text("r"),
        PathBuf::from("boot_id"),
    );
    assert_eq!(marker.shown(), &text("custody/fis-e1.json"));
    assert_eq!(marker.path(), Path::new("custody/fis-e1.json"));
}

/// A marker the stat finds where `exists` read no entry is removed: the existence check takes the
/// stat's answer. Control: with `exists` reading the entry the same marker is removed.
#[test]
fn a_marker_the_stat_finds_after_a_missed_lookup_is_removed() {
    let scratch = Scratch::new("marker-unseen");
    for unseen in [true, false] {
        let directory = scratch.path().join(format!("unseen-{unseen}"));
        fs::create_dir(&directory).expect("the directory is made");
        let marker = marker(&directory, directory.join("boot_id"));
        fs::write(marker.path(), "{}\n").expect("the marker is planted");
        let files = Steps {
            unseen: unseen.then(|| marker.path().to_path_buf()),
            ..Steps::default()
        };
        let mut section = section(&[("quarantine", Value::String(marker.shown().clone()))]);
        assert_eq!(marker.remove(&files, &mut section), Ok(()), "{unseen}");
        assert!(
            listing(&directory).is_empty(),
            "{unseen}: the marker is unlinked"
        );
        assert!(!section.contains("quarantine"), "{unseen}");
        assert_eq!(files.syncs(), 1, "{unseen}: the directory is synced");
    }
}

/// A refused open of the directory after the unlink is the removal's error naming the directory: the
/// marker is gone and the section is unchanged. Control: with the open passing the removal ends.
#[test]
fn a_refused_open_after_the_unlink_is_the_removal_s_error() {
    let scratch = Scratch::new("marker-open");
    for refused in [true, false] {
        let directory = scratch.path().join(format!("open-{refused}"));
        fs::create_dir(&directory).expect("the directory is made");
        let marker = marker(&directory, directory.join("boot_id"));
        fs::write(marker.path(), "{}\n").expect("the marker is planted");
        let files = Steps {
            open: refused.then(|| directory.clone()),
            ..Steps::default()
        };
        let mut section = section(&[("quarantine", Value::String(marker.shown().clone()))]);
        let before = section.clone();
        let removed = marker.remove(&files, &mut section);
        assert!(
            listing(&directory).is_empty(),
            "{refused}: the unlink stood"
        );
        if refused {
            let Err(Unremoved::Removal(error)) = removed else {
                panic!("{removed:?} is the removal's error");
            };
            assert_eq!(
                error.to_string(),
                scratch.filled("[Errno 13] Permission denied: '<d>/open-true'")
            );
            assert_eq!(section, before, "the section is unchanged");
        } else {
            assert_eq!(removed, Ok(()));
            assert!(!section.contains("quarantine"));
        }
    }
}
