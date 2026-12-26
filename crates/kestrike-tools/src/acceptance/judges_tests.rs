//! Each credit holds an adapter's result equal to its owning judge's, called by the case with the
//! context's documents, the parsed bytes of the adapter's file and their SHA-256, and holds that the
//! adapter opened the file once. Each refusal row holds the refusal of a read or a parse equal to
//! `read_named`'s or `parse`'s under the name the adapter gives the file.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Digests, ExistingJudges, compared};
use crate::acceptance::context_support::context;
use crate::acceptance::lane_support::{Bench, adapter_at, directory, made};
use crate::acceptance::{Context, Judges, LaneAdapter};
use crate::hit_gate::binding::read_named;
use crate::hit_gate::run_support::{IDS, at, stand_in};
use crate::hit_gate::test_support::DIGEST;
use crate::hit_gate::{Kind, Lane, ObligationIds, Refusal, parse};
use crate::json::{self, Object, Value};
use crate::measurement_frame::frame_support::Tree;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::report_support::{Campaign, manifest};
use crate::measurement_frame::test_support::Opens;
use crate::measurement_frame::{self as mf, Sources};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::recovery_packages::campaign_support::{Campaigns, campaign_of};
use crate::recovery_packages::filled::filled;
use crate::recovery_packages::repeat_support::{self, Run};
use crate::recovery_packages::{self as rp};
use crate::sizing_worksheet::check_support::{planted, word};
use crate::sizing_worksheet::evaluate_support::{
    DOCUMENT, Placed, about, default_records, worksheet,
};
use crate::sizing_worksheet::{self as sw, COUNTS, Constants};
use crate::text::Text;

const LONG: Duration = Duration::from_secs(60);
const PACKAGES: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const FRAME: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const SIZING: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const WORKSHEET: &str = "4444444444444444444444444444444444444444444444444444444444444444";
const GATE: &str = "5555555555555555555555555555555555555555555555555555555555555555";
const UNPINNED: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn digests() -> Digests {
    Digests {
        packages: Text::from(PACKAGES),
        frame: Text::from(FRAME),
        hit_gate: Text::from(GATE),
        worksheet: Text::from(SIZING),
    }
}

type Adapter = fn(&mut ExistingJudges<'_>, &Text) -> Result<Value, Refusal>;

fn judges<'j>(
    ctx: &'j Context,
    log: &'j Value,
    sources: &'j mut Sources,
    profile_lane: &'j Lane<'j>,
    constants: &'j mut Constants,
    adapter: LaneAdapter,
    digests: Digests,
) -> ExistingJudges<'j> {
    counted(
        ctx,
        log,
        sources,
        profile_lane,
        constants,
        adapter,
        digests,
        &COUNTS,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one input of ExistingJudges::new"
)]
fn counted<'j>(
    ctx: &'j Context,
    log: &'j Value,
    sources: &'j mut Sources,
    profile_lane: &'j Lane<'j>,
    constants: &'j mut Constants,
    adapter: LaneAdapter,
    digests: Digests,
    counts: &'j [&'j str],
) -> ExistingJudges<'j> {
    ExistingJudges::new(
        ctx,
        log,
        sources,
        profile_lane,
        adapter,
        digests,
        constants,
        counts,
    )
}

fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn idle(top: &Path) -> Sources {
    Sources::new(top.to_path_buf(), top.to_path_buf(), Vec::new())
        .with_cargo(top.join("absent-cargo").into_os_string())
}

fn spaced(value: &Value) -> Vec<u8> {
    let data = format!(" {}\n", json::line(value)).into_bytes();
    let again = json::line(&parse(&data, &Text::from("spaced")).expect("the bytes are JSON"));
    assert_ne!(sha(&data), sha(again.as_bytes()));
    data
}

fn placed(parent: &Path, name: &str, data: &[u8]) -> (PathBuf, Text, Opens) {
    let directory_path = parent.join("adapter");
    directory(&directory_path);
    let path = directory_path.join(name);
    made(&path, data);
    let named = Text::from_os(path.as_os_str());
    (path, named, Opens::own(&directory_path))
}

/// The control reads make two opens in one window, so a watch that merges repeated opens fails
/// `once`.
fn once(opens: &mut Opens, path: &Path, name: &str) {
    assert_eq!(opens.opened(), [name], "the adapter opens its file once");
    fs::read(path).expect("the file reads");
    fs::read(path).expect("the file reads again");
    assert_eq!(opens.opened(), [name, name], "the watch sees each open");
}

fn sha(data: &[u8]) -> Text {
    Text::from(hexdigest(data))
}

fn refused(found: &Result<Value, Refusal>) -> String {
    match found {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// `ExistingJudges::new` copies `catalog_sha256` and `quint_sha256` into `adapter.pinned` in that
/// order: with the two swapped, `lane` refuses before it starts a child, and with them in order it
/// starts one child and returns the adapter's own credit.
#[test]
fn lane_is_the_adapters_credit_under_the_pins_of_the_context() {
    let bench = Bench::new("judges-lane");
    let pins = bench.adapter(LONG).pinned;
    let (job, revision) = (Text::from("workspace"), Text::from("c".repeat(40)));
    let module = Text::from("lane-module");
    let evidence = bench.text("lane");
    let direct = bench
        .adapter(LONG)
        .lane(&job, Some(&module), &evidence, &revision);
    assert!(direct.is_ok(), "{direct:?}");
    assert_eq!(bench.starts().len(), 1);
    let mut sources = idle(bench.top());
    let mut constants = Constants::new();
    let mut ctx = context();
    for (catalog, quint, started) in [(&pins[1], &pins[0], 1), (&pins[0], &pins[1], 2)] {
        ctx.catalog_sha256 = catalog.to_string();
        ctx.quint_sha256 = quint.to_string();
        let mut adapter = bench.adapter(LONG);
        adapter.pinned = [Text::from(UNPINNED), Text::from(UNPINNED)];
        let lane = repeat_support::stand_in;
        let mut judges = judges(
            &ctx,
            &Value::Null,
            &mut sources,
            &lane,
            &mut constants,
            adapter,
            digests(),
        );
        assert_eq!(judges.adapter.pinned, [catalog.clone(), quint.clone()]);
        let found = judges.lane(&job, Some(&module), &evidence, &revision);
        let starts = bench.starts();
        assert_eq!(starts.len(), started);
        if started == 1 {
            assert_eq!(
                refused(&found),
                "the lane judge credits against the committed catalog and Quint manifest, not the \
                 ones this run names"
            );
        } else {
            assert_eq!(found, direct);
            assert_eq!(starts[1], starts[0]);
            assert!(starts[1].iter().any(|argument| argument == "lane-module"));
        }
    }
}

fn unreadable(path: &Text, what: &str) -> Result<Value, Refusal> {
    Err(read_named(&Value::String(path.clone()), what).expect_err("the path is unreadable"))
}

fn denying(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Ok(vec![Text::from("test denial")])
}

fn package_campaign(c: &mut Campaigns, document: &Value) -> Vec<u8> {
    let mut run = Run::new("CR-1");
    run.document = Some(document.clone());
    let runs = (1..=2).map(|repeat| c.run(repeat, &run)).collect();
    spaced(&Value::Object(campaign_of("CR-1", runs)))
}

/// The filled manifest, the same manifest with `packages.credit.interface` set to `native`, and
/// the same manifest less `platforms` give a receipt, a refusal and a fault of [`rp::judge`], and
/// `package` returns each as [`rp::judge`] gives it.
#[test]
fn package_is_the_packages_judgment_of_the_bytes_read_under_the_contexts_manifest() {
    let mut c = Campaigns::new("judges-package");
    let document = filled();
    let data = package_campaign(&mut c, &document);
    let mut uncredited = document.clone();
    if let Value::Object(manifest) = &mut uncredited
        && let Some(Value::Object(packages)) = manifest.get_mut("packages")
    {
        let mut credit = Object::new();
        credit.insert("interface", Value::String(Text::from("native")));
        packages.insert("credit", Value::Object(credit));
    }
    let mut bare = document.clone();
    if let Value::Object(manifest) = &mut bare {
        manifest.remove("platforms");
    }
    let scratch = PathBuf::from(c.directory());
    let (path, named, mut opens) = placed(&scratch, "campaign.json", &data);
    let campaign = parse(&data, &Text::from("campaign")).expect("the campaign is JSON");
    let mut sources = idle(&scratch);
    let mut constants = Constants::new();
    let mut ctx = context();
    ctx.manifest_sha256 = DIGEST.to_owned();
    for (manifest, kind) in [
        (&document, None),
        (&uncredited, Some(Kind::Refused)),
        (&bare, Some(Kind::Fault)),
    ] {
        ctx.document = manifest.clone();
        let lane = repeat_support::stand_in;
        let found = judges(
            &ctx,
            &Value::Null,
            &mut sources,
            &lane,
            &mut constants,
            adapter_at(&scratch, LONG),
            digests(),
        )
        .package(&named);
        once(&mut opens, &path, "campaign.json");
        let owned = rp::judge(
            manifest,
            &Text::from(DIGEST),
            &campaign,
            &lane,
            Some(&sha(&data)),
            &Text::from(PACKAGES),
        );
        assert_eq!(found, owned);
        assert_eq!(found.as_ref().err().map(Refusal::kind), kind);
        if let Ok(receipt) = &found {
            assert_eq!(at(receipt, "manifest_sha256"), &text(DIGEST));
            assert_eq!(at(receipt, "campaign_sha256"), &Value::String(sha(&data)));
            assert_eq!(at(receipt, "judge_sha256"), &text(PACKAGES));
        }
    }
    ctx.document = document.clone();
    let found = judges(
        &ctx,
        &Value::Null,
        &mut sources,
        &denying,
        &mut constants,
        adapter_at(&scratch, LONG),
        digests(),
    )
    .package(&named);
    once(&mut opens, &path, "campaign.json");
    let owned = rp::judge(
        &document,
        &Text::from(DIGEST),
        &campaign,
        &denying,
        Some(&sha(&data)),
        &Text::from(PACKAGES),
    );
    assert_eq!(found, owned);
    let receipt = found.expect("a receipt under a denying lane");
    let Value::Array(repeats) = at(&receipt, "repeats") else {
        panic!("the receipt lists its repeats");
    };
    assert_eq!(repeats.len(), 2);
    for repeat in repeats {
        assert_eq!(
            at(repeat, "missing"),
            &text("Refusal: uncredited: test denial")
        );
    }
}

#[test]
fn comparison_is_the_frames_report_of_the_bytes_read_beside_the_campaigns_revision() {
    let (records, log) = committed();
    let mut c = Campaign::new(records);
    let commit = at(at(&c.value, "revision"), "commit").clone();
    let patch = at(at(&c.value, "revision"), "patch_sha256").clone();
    let Value::String(candidate) = &commit else {
        panic!("the campaign names its commit");
    };
    let gate = format!(
        r#"{{"campaign": "hit-gate-0", "main": "{}", "candidate": "{candidate}", "runs": []}}"#,
        "a".repeat(40)
    );
    let gate = c.file("hit-gate.json", gate.as_bytes());
    c.fields().insert("hit_gate", gate);
    c.hit(None, &[]);
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let mut constants = Constants::new();
    let mut ctx = context();
    ctx.records = records.clone();
    ctx.document = manifest().clone();
    ctx.manifest_sha256 = UNPINNED.to_owned();
    ctx.catalog = Object::new();
    for id in IDS.iter() {
        let Value::String(id) = id else {
            panic!("an id is a text, not {id:?}");
        };
        ctx.catalog.insert(id.clone(), Value::Object(Object::new()));
    }
    let ids = &*IDS;
    let lane = stand_in;
    for (name, data) in [
        ("campaign.json", spaced(&c.value)),
        ("listed.json", b"[]".to_vec()),
    ] {
        let scratch = Scratch::new("judges-comparison");
        let (path, named, mut opens) = placed(&scratch.0, name, &data);
        let found = judges(
            &ctx,
            log,
            &mut sources,
            &lane,
            &mut constants,
            adapter_at(&scratch.0, LONG),
            digests(),
        )
        .comparison(&named);
        once(&mut opens, &path, name);
        let campaign = parse(&data, &Text::from("campaign")).expect("the campaign is JSON");
        let mut owned = |ids: &ObligationIds| {
            mf::report(
                &mut sources,
                records,
                log,
                &campaign,
                &sha(&data),
                manifest(),
                &Text::from(UNPINNED),
                ids,
                &lane,
                mf::Judges {
                    frame: &Text::from(FRAME),
                    hit_gate: &Text::from(GATE),
                },
            )
        };
        match owned(ids) {
            Ok(receipt) => {
                assert_eq!(name, "campaign.json", "{receipt:?}");
                let unlisted = ObligationIds::of(&[]).expect("an empty set");
                assert_ne!(owned(&unlisted), Ok(receipt.clone()));
                assert_eq!(at(&receipt, "manifest_sha256"), &text(UNPINNED));
                assert_eq!(at(&receipt, "campaign_sha256"), &Value::String(sha(&data)));
                assert_eq!(at(&receipt, "judge_sha256"), &text(FRAME));
                let mut expected = Object::new();
                expected.insert("receipt", receipt);
                expected.insert("revision", commit.clone());
                expected.insert("patch", patch.clone());
                assert_eq!(found, Ok(Value::Object(expected)));
            }
            Err(refusal) => {
                assert_eq!(name, "listed.json", "{refusal:?}");
                assert_eq!(refusal.kind(), Kind::Refused);
                assert_eq!(found, Err(refusal));
            }
        }
    }
}

type Forms = Result<(Value, Value), &'static str>;

#[test]
fn compared_reads_each_form_of_the_revision_behind_the_report() {
    let text = |value: &str| Value::String(Text::from(value));
    let null = || Ok((Value::Null, Value::Null));
    let rows: [(&str, Forms); 11] = [
        (
            r#"{"revision": {"commit": "c", "patch_sha256": "p"}}"#,
            Ok((text("c"), text("p"))),
        ),
        (
            r#"{"revision": {"commit": "c"}}"#,
            Ok((text("c"), Value::Null)),
        ),
        (r#"{"revision": {}}"#, null()),
        (r#"{"revision": []}"#, null()),
        (r#"{"revision": null}"#, null()),
        ("{}", null()),
        (
            r#"{"revision": "c"}"#,
            Err("campaign.revision is no object: str"),
        ),
        (
            r#"{"revision": [1]}"#,
            Err("campaign.revision is no object: list"),
        ),
        ("[1]", Err("campaign is no object: list")),
        ("[]", Err("campaign is no object: list")),
        ("false", Err("campaign is no object: False")),
    ];
    let receipt = text("receipt");
    for (campaign, expected) in rows {
        let scratch = Scratch::new("judges-compared");
        let spaced = format!(" {campaign}\n");
        let data = spaced.as_bytes();
        let (path, named, mut opens) = placed(&scratch.0, "campaign.json", data);
        let found = compared(&named, |parsed, digest| {
            assert_eq!(Some(parsed), json::parse(campaign).ok().as_ref());
            assert_eq!(*digest, sha(data));
            Ok(receipt.clone())
        });
        once(&mut opens, &path, "campaign.json");
        match expected {
            Ok((revision, patch)) => {
                let mut comparison = Object::new();
                comparison.insert("receipt", receipt.clone());
                comparison.insert("revision", revision);
                comparison.insert("patch", patch);
                assert_eq!(found, Ok(Value::Object(comparison)), "{campaign}");
            }
            Err(sentence) => {
                let fault = found.expect_err(campaign);
                assert_eq!(fault.kind(), Kind::Fault, "{campaign}");
                assert_eq!(fault.sentence().to_string(), sentence);
            }
        }
        for owned in [
            Refusal::refused(Text::from("the report refuses")),
            Refusal::fault(Text::from("the report faults")),
        ] {
            let found = compared(&named, |_, _| Err(owned.clone()));
            assert_eq!(found, Err(owned), "{campaign}");
        }
    }
}

#[test]
fn sizing_is_the_worksheets_evaluation_of_the_bytes_read_under_the_contexts_worksheet() {
    let held = default_records();
    let sheet = worksheet(&held);
    let sheet_data = spaced(&sheet);
    let inputs = Placed::of(&DOCUMENT, 1);
    let planted = planted();
    let (mut sources, mut constants) = planted.sources();
    let mut ctx = context();
    ctx.records = held.clone();
    ctx.sizing = sheet_data.clone();
    ctx.sizing_sha256 = WORKSHEET.to_owned();
    assert_ne!(sha(&sheet_data), Text::from(WORKSHEET));
    ctx.manifest_sha256 = word(about("manifest_sha256")).to_owned();
    let frame = word(about("measurement_frame_sha256"));
    let judge = word(about("sizing_worksheet_sha256"));
    let lane = stand_in;
    let admitted = spaced(&inputs.document);
    let rows: [(Vec<u8>, Option<&str>); 2] = [
        (admitted.clone(), None),
        (
            b"{}".to_vec(),
            Some("malformed inputs file: its keys are not receipt and values"),
        ),
    ];
    for (data, refusal) in rows {
        let scratch = Scratch::under(&inputs.scratch.0, "judges-sizing");
        let (path, named, mut opens) = placed(&scratch.0, "inputs.json", &data);
        let found = judges(
            &ctx,
            &Value::Null,
            &mut sources,
            &lane,
            &mut constants,
            adapter_at(&scratch.0, LONG),
            Digests {
                frame: Text::from(frame),
                worksheet: Text::from(judge),
                ..digests()
            },
        )
        .sizing(&named);
        once(&mut opens, &path, "inputs.json");
        let owned = sw::evaluate(
            &sheet,
            &sw::input_lines(&sheet_data).expect("the lines fit"),
            &held,
            &parse(&data, &Text::from("inputs")).expect("the inputs are JSON"),
            &Text::from(WORKSHEET),
            &sha(&data),
            &Text::from(ctx.manifest_sha256.as_str()),
            sw::Judges {
                frame: &Text::from(frame),
                worksheet: &Text::from(judge),
            },
            &mut sources,
            &mut constants,
            &COUNTS,
        );
        assert_eq!(found, owned);
        match refusal {
            None => {
                let out = found.as_ref().expect("the evaluation's output");
                assert_eq!(at(out, "worksheet_sha256"), &text(WORKSHEET));
                assert_eq!(at(out, "inputs_sha256"), &Value::String(sha(&data)));
                assert_eq!(at(out, "judge_sha256"), &text(judge));
                assert_eq!(at(out, "receipt_reasons"), &Value::Array(Vec::new()));
            }
            Some(sentence) => assert_eq!(refused(&found), sentence),
        }
    }
    let document = parse(&admitted, &Text::from("inputs")).expect("the inputs are JSON");
    let scratch = Scratch::under(&inputs.scratch.0, "judges-sizing-arms");
    let (path, named, mut opens) = placed(&scratch.0, "inputs.json", &admitted);
    let mut ratio = COUNTS.to_vec();
    ratio.push("ratio");
    for (counts, manifest_sha256) in [
        (&ratio[..], ctx.manifest_sha256.clone()),
        (&COUNTS[..], UNPINNED.to_owned()),
    ] {
        let mut arm = context();
        arm.records = held.clone();
        arm.sizing = sheet_data.clone();
        arm.sizing_sha256 = WORKSHEET.to_owned();
        arm.manifest_sha256 = manifest_sha256.clone();
        let found = counted(
            &arm,
            &Value::Null,
            &mut sources,
            &lane,
            &mut constants,
            adapter_at(&scratch.0, LONG),
            Digests {
                frame: Text::from(frame),
                worksheet: Text::from(judge),
                ..digests()
            },
            counts,
        )
        .sizing(&named);
        once(&mut opens, &path, "inputs.json");
        let mut evaluated = |counts: &[&str], manifest_sha256: &str| {
            sw::evaluate(
                &sheet,
                &sw::input_lines(&sheet_data).expect("the lines fit"),
                &held,
                &document,
                &Text::from(WORKSHEET),
                &sha(&admitted),
                &Text::from(manifest_sha256),
                sw::Judges {
                    frame: &Text::from(frame),
                    worksheet: &Text::from(judge),
                },
                &mut sources,
                &mut constants,
                counts,
            )
        };
        let owned = evaluated(counts, &manifest_sha256);
        let usual = evaluated(&COUNTS, word(about("manifest_sha256")));
        assert_eq!(found, owned);
        assert_ne!(found, usual);
        if counts.len() == ratio.len() {
            refused(&found);
        } else {
            let reasons = at(found.as_ref().expect("an output"), "receipt_reasons");
            assert_ne!(reasons, &Value::Array(Vec::new()));
        }
    }
}

const ACUTE: &str = "absent-\u{e9}.json";
const UNASSIGNED: &str = "absent-\u{378}.json";

const UNREADABLE: [(&str, &str, &str); 6] = [
    (
        "package",
        ACUTE,
        "package campaign '{dir}/absent-\u{e9}.json' is unreadable: ",
    ),
    (
        "comparison",
        ACUTE,
        "comparison campaign '{dir}/absent-\u{e9}.json' is unreadable: ",
    ),
    (
        "sizing",
        ACUTE,
        "sizing inputs file '{dir}/absent-\u{e9}.json' is unreadable: ",
    ),
    (
        "package",
        UNASSIGNED,
        "package campaign '{dir}/absent-\\u0378.json' is unreadable: ",
    ),
    (
        "comparison",
        UNASSIGNED,
        "comparison campaign '{dir}/absent-\\u0378.json' is unreadable: ",
    ),
    (
        "sizing",
        UNASSIGNED,
        "sizing inputs file '{dir}/absent-\\u0378.json' is unreadable: ",
    ),
];

const ADAPTERS: [(&str, Adapter); 3] = [
    ("package", |judges, path| judges.package(path)),
    ("comparison", |judges, path| judges.comparison(path)),
    ("sizing", |judges, path| judges.sizing(path)),
];

#[test]
fn each_read_and_parse_is_refused_under_the_names_of_its_adapter() {
    let scratch = Scratch::new("judges-refused");
    let dir = scratch
        .0
        .to_str()
        .expect("the scratch path is UTF-8")
        .to_owned();
    assert!(
        Text::from(dir.as_str()).repr() == format!("'{dir}'"),
        "the recorded sentences quote the scratch path {dir} as it stands, so the runner's \
         temporary directory holds no character that the library escapes"
    );
    let (bad, bad_path, _) = placed(&scratch.0, "bad.json", b"{");
    let bare = Scratch::new("judges-bare");
    let (_, good_path, _) = placed(&bare.0, "good.json", b"{}");
    let mut sources = idle(&scratch.0);
    let mut constants = Constants::new();
    let lane = stand_in;
    let mut ctx = context();
    ctx.sizing = b"{}".to_vec();
    let mut first = judges(
        &ctx,
        &Value::Null,
        &mut sources,
        &lane,
        &mut constants,
        adapter_at(&scratch.0, LONG),
        digests(),
    );
    for ((subject, adapter), (recorded, name, script)) in ADAPTERS.iter().cycle().zip(UNREADABLE) {
        assert!(recorded.starts_with(subject));
        let script = script.replace("{dir}", &dir);
        let library = script.replace("\\u0378", "\u{378}");
        let path = Text::from(format!("{dir}/{name}"));
        let found = adapter(&mut first, &path);
        let what = &script[..script.find(" '").expect("a quote")];
        assert_eq!(found, unreadable(&path, what));
        let found = refused(&found);
        assert!(found.starts_with(&library), "{found}");
        assert_eq!(found.starts_with(&script), name == ACUTE, "{found}");
    }
    let shown = bad.display().to_string();
    let working = env::current_dir().expect("the working directory");
    let up = working
        .components()
        .skip(1)
        .map(|_| "..")
        .collect::<Vec<_>>();
    let up = if up.is_empty() {
        ".".to_owned()
    } else {
        up.join("/")
    };
    let relative = format!("{up}{shown}");
    assert!(Path::new(&relative).is_relative(), "{relative}");
    let relative_path = Text::from(relative.as_str());
    for (path, spelled) in [(&bad_path, &shown), (&relative_path, &relative)] {
        for ((_, adapter), label) in ADAPTERS.iter().zip([
            format!("campaign {spelled}"),
            format!("campaign {spelled}"),
            spelled.clone(),
        ]) {
            let found = adapter(&mut first, path);
            assert!(
                refused(&found).starts_with(&format!("{label} is not JSON: ")),
                "{found:?}"
            );
            assert_eq!(found, parse(b"{", &Text::from(label.as_str())));
        }
    }
    let mut unparsed = context();
    unparsed.sizing = b"{".to_vec();
    let mut second = judges(
        &unparsed,
        &Value::Null,
        &mut sources,
        &lane,
        &mut constants,
        adapter_at(&scratch.0, LONG),
        digests(),
    );
    for path in [&good_path, &bad_path] {
        let found = second.sizing(path);
        assert!(
            refused(&found).starts_with("sizing worksheet is not JSON: "),
            "{found:?}"
        );
        assert_eq!(found, parse(b"{", &Text::from("sizing worksheet")));
    }
    let absent = Text::from(format!("{dir}/absent.json"));
    let found = second.sizing(&absent);
    assert!(
        refused(&found).starts_with("sizing inputs file '"),
        "{found:?}"
    );
    assert_eq!(found, unreadable(&absent, "sizing inputs file"));
}

#[test]
fn each_adapter_refuses_a_file_that_repeats_an_object_key() {
    const TWICE: &[u8] = br#"{"revision": {"commit": 1, "commit": 2}, "revision": {}}"#;
    let scratch = Scratch::new("judges-repeated");
    let (file, path, _) = placed(&scratch.0, "twice.json", TWICE);
    let shown = file.display().to_string();
    let mut sources = idle(&scratch.0);
    let mut constants = Constants::new();
    let lane = stand_in;
    let mut ctx = context();
    ctx.sizing = b"{}".to_vec();
    let mut sound = judges(
        &ctx,
        &Value::Null,
        &mut sources,
        &lane,
        &mut constants,
        adapter_at(&scratch.0, LONG),
        digests(),
    );
    for ((subject, adapter), label) in ADAPTERS.iter().zip([
        format!("campaign {shown}"),
        format!("campaign {shown}"),
        shown.clone(),
    ]) {
        let found = adapter(&mut sound, &path);
        assert_eq!(
            refused(&found),
            format!("{label} repeats the object key 'commit'"),
            "{subject}"
        );
    }
    let mut twice = context();
    twice.sizing = TWICE.to_vec();
    let bare = Scratch::new("judges-repeated-bare");
    let (_, good, _) = placed(&bare.0, "good.json", b"{}");
    let mut worksheet = judges(
        &twice,
        &Value::Null,
        &mut sources,
        &lane,
        &mut constants,
        adapter_at(&scratch.0, LONG),
        digests(),
    );
    assert_eq!(
        refused(&worksheet.sizing(&good)),
        "sizing worksheet repeats the object key 'commit'"
    );
}
