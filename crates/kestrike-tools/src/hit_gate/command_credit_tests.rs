//! Campaign cases reuse the lane receipt templates across runs.

use std::fmt::Write as _;

use super::{
    Arranged, CANDIDATE, DirBuilder, DirBuilderExt, Logged, MAIN, OsString, ROADS, Road, Scratch,
    Value, as_object_mut, at, at_mut, document_text, file, input, integer, items, json,
    judge_sha256, masked, members, object_of, observer_log, python, row, run_files, scratch, text,
    utf8,
};
use crate::hit_gate::run_support::at as node;
use crate::hit_gate::test_support::replay_support::used;

const REQUESTS: u64 = 25_200;
const CONTROL: &str = "a scheduled campaign whose first run's receipts name main";

#[path = "command_rule_tests.rs"]
mod rules;

fn manifest() -> Value {
    let mut manifest = json::parse_unique(&document_text("supported")).expect("manifest JSON");
    let q = at_mut(&mut manifest, "qualification");
    let workload = at_mut(at_mut(q, "workloads"), "request-weighted");
    as_object_mut(workload).insert("weights", Value::Array([1, 0, 0, 0].map(integer).to_vec()));
    as_object_mut(at_mut(q, "protocol")).insert("requests", integer(REQUESTS));
    manifest
}

/// `receipt` is the lane receipt template of `role` under the episode `id`, `revision` and the
/// manifest digest `manifest`, with the client's observation of its samples, as the recording
/// held it: its cases hold no `end` member, as a role that ran with no observer directory
/// leaves them.
fn receipt(
    role: &str,
    id: &str,
    revision: &str,
    manifest: &str,
    observation: (&str, u64),
) -> String {
    let filename = text(&format!("{role}.json"));
    let template = items(at(row(CONTROL), "steps"))
        .iter()
        .map(items)
        .find(|step| step[1] == filename)
        .expect("one lane receipt template");
    let source = json::parse_unique(&utf8(&template[2])).expect("receipt JSON");
    let source = json::text(&source);
    let episode = r#""episode":"another""#;
    assert!(source.contains(episode));
    let mut receipt = json::parse_unique(&source.replace(episode, &format!(r#""episode":"{id}""#)))
        .expect("receipt JSON with run episode");
    let hardware = at_mut(&mut receipt, "hardware");
    let section = as_object_mut(hardware);
    section.insert("revision", text(revision));
    section.insert("manifest_sha256", text(manifest));
    if role == "client" {
        let Value::Array(cases) = at_mut(hardware, "cases") else {
            panic!("expected cases");
        };
        let case = as_object_mut(&mut cases[0]);
        let (digest, misses) = observation;
        let detail = format!(
            "samples {REQUESTS} hits {} sha256 {digest}",
            REQUESTS - misses
        );
        let event = object_of(vec![
            ("kind", text("observed")),
            ("profile", text("hit-gate")),
            ("role", text(role)),
            ("episode", text(id)),
            ("ordinal", integer(5)),
            ("name", text("hit-gate")),
            ("detail", text(&detail)),
            ("case", at(case, "id").clone()),
            ("after", object_of(vec![("owner", integer(2))])),
        ]);
        case.insert("observed", Value::Array(vec![event]));
    }
    json::text(&receipt)
}

/// `whole` returns `source`, a receipt as the recording held it, with an exit event as the last
/// member of each case it records: the event of the receipt's profile, role and episode, of
/// the case and of its `exit`, stamped with a host and a clock reading as a lane's observer
/// stamps it, so that the run can be laid whole. A text that is no receipt with recorded cases
/// stands as it is. `whole` holds the difference to that one member: the receipt it returns,
/// read through [`as_recorded`], is `source` byte for byte.
fn whole(source: String) -> String {
    let Ok(mut receipt @ Value::Object(_)) = json::parse_unique(&source) else {
        return source;
    };
    let Some(Value::Object(section)) = as_object_mut(&mut receipt).get_mut("hardware") else {
        return source;
    };
    let named = |key: &str| section.get(key).cloned().unwrap_or(Value::Null);
    let (profile, role, episode) = (named("profile"), named("role"), named("episode"));
    let Value::String(name) = &role else {
        return source;
    };
    let ordinal = if *name == "client" { 7 } else { 9 };
    let host = text(&format!("{name}.recorded"));
    let Some(Value::Array(cases)) = section.get_mut("cases") else {
        return source;
    };
    let mut ended = false;
    for case in cases {
        let Value::Object(case) = case else {
            continue;
        };
        assert!(case.get("end").is_none(), "a recorded case holds no end");
        let exit = object_of(vec![
            ("kind", text("exit")),
            ("profile", profile.clone()),
            ("role", role.clone()),
            ("episode", episode.clone()),
            ("ordinal", integer(ordinal)),
            ("case", at(case, "id").clone()),
            ("status", at(case, "exit").clone()),
            ("host", host.clone()),
            ("monotonic_ns", integer(ordinal * 1_000_000_000)),
        ]);
        case.insert("end", exit);
        ended = true;
    }
    if !ended {
        return source;
    }
    let written = json::text(&receipt);
    assert_eq!(
        as_recorded(written.as_bytes()),
        source.as_bytes(),
        "a receipt laid whole differs from the recorded one by its exit events alone"
    );
    written
}

/// `as_recorded` returns `bytes`, a receipt that [`whole`] wrote, as the recording held it:
/// written again without the `end` member of each case that records an exit event, which the
/// template does not hold. Any other text stands as it is.
fn as_recorded(bytes: &[u8]) -> Vec<u8> {
    let parsed = std::str::from_utf8(bytes).ok().map(json::parse_unique);
    let Some(Ok(mut receipt @ Value::Object(_))) = parsed else {
        return bytes.to_vec();
    };
    let Some(Value::Object(hardware)) = as_object_mut(&mut receipt).get_mut("hardware") else {
        return bytes.to_vec();
    };
    let Some(Value::Array(cases)) = hardware.get_mut("cases") else {
        return bytes.to_vec();
    };
    let mut ended = false;
    for case in cases {
        if let Value::Object(case) = case
            && matches!(case.get("end"), Some(Value::Object(_)))
        {
            case.remove("end");
            ended = true;
        }
    }
    if ended {
        json::text(&receipt).into_bytes()
    } else {
        bytes.to_vec()
    }
}

fn samples(
    variant: &str,
    index: u64,
    (arm, null): (&str, bool),
    (workload, spec): (&str, &Value),
    seed: &str,
    previous: &str,
) -> (String, u64) {
    let b = !null && arm == "B";
    let a = !null && arm == "A";
    let first = index == rules::changed_run(variant);
    let (rate, slots) = (
        2000 + u64::from(variant == "rate" && first),
        2 + u64::from(variant == "plan" && first),
    );
    let offset = if variant == "reused-body" && index == 1 {
        0
    } else {
        index
    };
    let latency = match variant {
        "contrast" if b => 300,
        "band" if null && arm == "B" => 300,
        "ceiling" if !null => 1000,
        _ => 200,
    };
    let misses = match variant {
        "non-hits" if b => 101,
        "main-non-hits" if a => 101,
        "position-hits" if first => REQUESTS - 999,
        _ => 0,
    };
    let previous = if variant == "predecessor" && first {
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    } else {
        previous
    };
    let records = json::text(node(spec, "records"));
    let weights = json::text(node(spec, "weights"));
    let header = format!(
        "{{\"workload\":\"{workload}\",\"records\":{records},\"weights\":{weights},\"rate\":{rate},\"requests\":{REQUESTS},\"seed\":{seed},\"previous\":\"{previous}\",\"slots\":{slots},\"source\":0,\"started_unix_ms\":0}}\n"
    );
    let mut samples = if first {
        rules::header_change(variant, header)
    } else {
        header
    };
    for i in 0..REQUESTS - u64::from(variant == "file-count" && first) {
        if first && i == 1 {
            if let Some(depth) = rules::evidence_depth(variant, "sample") {
                writeln!(samples, "{}", super::nested_arrays(depth)).expect("write sample");
                continue;
            }
            match variant {
                "sample-json" => {
                    samples.push_str("!\n");
                    continue;
                }
                "sample-number" => {
                    writeln!(samples, "{}", "1".repeat(65)).expect("write sample");
                    continue;
                }
                "sample-shape" => {
                    samples.push_str("[0]\n");
                    continue;
                }
                "sample-depth-syntax" => {
                    writeln!(samples, "{{}}{}", super::nested_arrays(901)).expect("write sample");
                    continue;
                }
                _ => (),
            }
        }
        let t = offset + i * 500 + u64::from(variant == "interval" && first && i == 1);
        let a = t + if variant == "lag" && first && i == 0 {
            1001
        } else {
            0
        };
        let record = if workload == "large-object" {
            2
        } else {
            u64::from(variant == "draw" && first && i == 1)
        };
        let (wait, extra, other) = rules::timing(variant, b, i);
        let admitted = a + wait;
        let source = other + u64::from(variant == "min-hits" && b && i < 300);
        let stratum = if i < misses { "miss" } else { "hit" };
        writeln!(
            samples,
            "[{t},{a},{admitted},{},{record},\"{stratum}\",{source}]",
            admitted + latency + extra
        )
        .expect("write sample");
    }
    if variant == "last-line-feed" && first {
        samples.push('!');
    }
    (samples, misses)
}
fn arranged(manifest: &Value, digest: &str, schedule: &str, variant: &str, road: Road) -> Arranged {
    arranged_cells(
        manifest,
        digest,
        &[("request-weighted", schedule)],
        variant,
        road,
    )
}

/// `arranged_cells` writes a campaign of the cells' schedules into a scratch directory. For
/// [`Road::Library`] the inputs are the recording's, byte for byte: each receipt stands alone,
/// and its cases hold no `end` member. For [`Road::Entry`] each run is laid whole, and the
/// receipts differ from the recorded ones by the exit event [`whole`] gives each case alone:
/// the scratch directory stands in a directory of its own beside the directory `observer`,
/// beside a run's receipts stand the transcripts of their cases, and the observer's log of the
/// run's episode holds the events its receipts record, as [`run_files`] and [`observer_log`]
/// lay them from the receipts as they are written, so a receipt that is no JSON or holds no
/// case adds nothing.
fn arranged_cells(
    manifest: &Value,
    digest: &str,
    cells: &[(&str, &str)],
    variant: &str,
    road: Road,
) -> Arranged {
    let (holder, scratch) = match road {
        Road::Library => (None, scratch("hit-gate-credit")),
        Road::Entry => {
            let holder = scratch("hit-gate-credit");
            let scratch = masked(0o022, || Scratch::under(&holder.0, "run"));
            DirBuilder::new()
                .mode(0o700)
                .create(holder.0.join("observer"))
                .expect("the observer directory is made");
            (Some(holder), scratch)
        }
    };
    let mut written = Vec::new();
    let mut put = |name: String, bytes: String| {
        file(&scratch.0.join(&name), bytes.as_bytes());
        written.push((name, bytes.into_bytes()));
    };
    put("manifest.json".into(), json::text(manifest));
    put("catalog.json".into(), input("catalog"));
    let q = node(manifest, "qualification");
    let mut campaign_id = None;
    let mut runs = Vec::new();
    for &(workload, schedule) in cells {
        let spec = node(node(q, "workloads"), workload);
        let mut lines = schedule.lines();
        let first = json::parse_unique(lines.next().expect("the campaign line stands"))
            .expect("schedule JSON");
        let id = utf8(node(&first, "campaign"));
        let seed = json::text(node(&first, "seed"));
        assert_eq!(campaign_id.get_or_insert_with(|| id.clone()), &id);
        let mut previous = "none".to_owned();
        let offset = runs.len() as u64;
        for (index, line) in (offset..).zip(lines) {
            let position = json::parse_unique(line).expect("a schedule position is JSON");
            let fields = ["block", "slot", "repeat"].map(|field| node(&position, field));
            let [block, slot, repeat] = fields.map(json::text);
            let episode = format!("{id}-{workload}-idle-x0-b{block}-s{slot}-r{repeat}");
            let arm = utf8(node(&position, "arm"));
            let null = match node(&position, "null") {
                Value::Bool(null) => *null,
                _ => panic!("the schedule names whether this is a null block"),
            };
            let revision = if !null && arm == "B" { CANDIDATE } else { MAIN };
            let (mut samples, misses) = samples(
                variant,
                index,
                (&arm, null),
                (workload, spec),
                &seed,
                &previous,
            );
            previous = python::hexdigest(samples.as_bytes());
            if variant == "digest" && index == 0 {
                samples.push('\n');
            }
            let artifact = format!("{index}.samples");
            if variant != "samples-missing" || index != 0 {
                put(artifact.clone(), samples);
            }
            let mut logged = Logged::new();
            let receipts = ["owner", "client"].map(|role| {
                let name = format!("{index}.{role}.json");
                if !(variant == "receipt-missing" && index == 0 && role == "owner") {
                    let mut source = receipt(role, &episode, revision, digest, (&previous, misses));
                    if (index == rules::changed_run(variant) && variant != "cross-cell-host")
                        || (variant == "cross-cell-host" && workload == "large-object")
                    {
                        source = rules::receipt_change(variant, role, source);
                    }
                    if holder.is_some() {
                        source = whole(source);
                        if let Ok(written) = json::parse_unique(&source) {
                            run_files(&scratch.0, &written, &mut logged);
                        }
                    }
                    put(name.clone(), source);
                }
                text(&name)
            });
            if let Some(holder) = &holder
                && !logged.is_empty()
            {
                observer_log(&holder.0.join("observer"), &episode, logged);
            }
            runs.push(object_of(vec![
                ("workload", text(workload)),
                ("phase", text("idle")),
                ("permille", integer(0)),
                ("block", fields[0].clone()),
                ("slot", fields[1].clone()),
                ("repeat", fields[2].clone()),
                ("receipts", Value::Array(receipts.to_vec())),
                ("samples", text(&artifact)),
            ]));
        }
        assert_eq!(runs.len() as u64 - offset, 16, "{workload}");
    }
    if variant == "publish-blocked" {
        for share in items(node(node(q, "pacing"), "ladder_permille")) {
            runs.push(object_of(vec![
                ("workload", text("request-weighted")),
                ("phase", text("publish")),
                ("permille", share.clone()),
                ("block", integer(0)),
                ("slot", integer(0)),
                ("repeat", integer(0)),
                ("receipts", Value::Array(Vec::new())),
            ]));
        }
    }
    let id = campaign_id.expect("at least one cell supplies the campaign ID");
    let mut safety = members(&json::parse_unique(r#"{"tag":null,"owner":"qa","budget_usd":1,"deadline":"2031-01-01T00:00:00Z","teardown_on_failure":true,"resources":[],"teardown":[],"preexisting":[],"standing":[],"residue":[]}"#).expect("safety JSON")).clone();
    safety.insert(
        "tag",
        object_of(vec![("key", text("gate")), ("value", text(&id))]),
    );
    let standing = ["i-owner", "i-client", "vol-1", "i-owner-2"]
        .into_iter()
        .filter(|id| match *id {
            "vol-1" => variant != "standing",
            "i-owner-2" => matches!(variant, "same-cell-identity" | "cross-cell-host"),
            _ => true,
        })
        .map(text)
        .collect();
    safety.insert("standing", Value::Array(standing));
    let campaign = object_of(vec![
        ("campaign", text(&id)),
        ("main", text(MAIN)),
        ("candidate", text(CANDIDATE)),
        ("runs", Value::Array(runs)),
        ("safety", Value::Object(safety)),
    ]);
    put("campaign.json".into(), json::text(&campaign));
    let args = [
        "judge",
        "--manifest",
        "manifest.json",
        "--obligations",
        "catalog.json",
        "--campaign",
        "campaign.json",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let laid = super::names_in(&scratch.0)
        .into_iter()
        .filter(|name| written.iter().all(|(input, _)| input != name))
        .map(|name| {
            let bytes = super::fs::read(scratch.0.join(&name)).expect("a laid file reads");
            (name, bytes)
        })
        .collect();
    Arranged {
        scratch,
        written,
        laid,
        args,
        mask: 0o022,
        cwd: true,
        _holder: holder,
    }
}

/// Each recorded row of a credited cell is held twice. On [`Road::Library`] the recording's own
/// inputs, whose receipts stand alone, go to the library's judgment of the decoded receipts,
/// where the recording's rule still stands. On [`Road::Entry`] the same campaign, each run laid
/// whole, goes to the tool's entry, whose receipts differ from the recorded ones by the exit
/// event of each case alone. Both roads give the recorded exit, streams, cell and standard
/// output, and leave the scratch tree as it was.
#[test]
fn each_credited_cell_row_reaches_the_tool_entry() {
    let fixture = json::parse_unique(include_str!("command_credit_recorded.json"))
        .expect("credit rows are JSON");
    let manifest = manifest();
    let digest = python::hexdigest(json::text(&manifest).as_bytes());
    assert_eq!(
        digest,
        utf8(node(node(&fixture, "recorded"), "manifest_sha256"))
    );
    let schedule = utf8(node(&fixture, "schedule"));
    let rows = members(node(&fixture, "rows"));
    for (name, road) in [
        "clean",
        "digest",
        "predecessor",
        "contrast",
        "lag",
        "interval",
        "draw",
        "rate",
        "band",
        "non-hits",
        "ceiling",
        "main-non-hits",
        "position-hits",
        "min-hits",
        "standing",
        "reused-body",
        "plan",
    ]
    .into_iter()
    .flat_map(|name| ROADS.map(|road| (name, road)))
    {
        let expected = members(at(rows, name));
        let arrange = arranged(&manifest, &digest, &schedule, name, road);
        let before = arrange.after();
        let found = road.ran(&arrange);
        assert_eq!(
            integer(u64::from(found.exit)),
            *at(expected, "exit"),
            "{name}"
        );
        assert_eq!(found.err, utf8(at(expected, "stderr")), "{name}");
        assert_eq!(arrange.after(), before, "{name}: input tree changed");
        let receipt = json::parse_unique(&found.out).expect("judge prints a receipt");
        assert_eq!(
            node(&receipt, "judge_sha256"),
            &text(judge_sha256()),
            "{name}"
        );
        let cell = node(node(&receipt, "cells"), "request-weighted/idle/0");
        for field in ["verdict", "reasons", "bound"] {
            assert_eq!(
                node(cell, field),
                node(at(expected, "cell"), field),
                "{name}: {field}"
            );
        }
        let normalized = found.out.replace(
            &format!(r#""judge_sha256": "{}""#, judge_sha256()),
            r#""judge_sha256": "{judge_sha256}""#,
        );
        assert_eq!(
            python::hexdigest(normalized.as_bytes()),
            utf8(at(expected, "stdout_sha256")),
            "{name}"
        );
        used("credit through command", name);
    }
}

/// The recorded inputs of the row `clean`, whose receipts stand alone and whose cases hold no
/// exit event, pass the cell through the library's judgment of the decoded receipts, as the
/// row records. Given to the tool's entry, the same inputs leave the cell inconclusive by the
/// files of its first run: neither role's standard output transcript is there. So each
/// recorded row is held on two roads, and the entry's road lays each run whole.
#[test]
fn the_recorded_receipts_alone_are_uncredited_at_the_tool_entry_by_their_run_s_files() {
    let fixture = json::parse_unique(include_str!("command_credit_recorded.json"))
        .expect("credit rows are JSON");
    let manifest = manifest();
    let digest = python::hexdigest(json::text(&manifest).as_bytes());
    let schedule = utf8(node(&fixture, "schedule"));
    let arrange = arranged(&manifest, &digest, &schedule, "clean", Road::Library);
    let cell = |road: Road| {
        let found = road.ran(&arrange);
        let receipt = json::parse_unique(&found.out).expect("judge prints a receipt");
        node(node(&receipt, "cells"), "request-weighted/idle/0").clone()
    };
    assert_eq!(node(&cell(Road::Library), "verdict"), &text("pass"));
    let mut lines = schedule.lines();
    let named = |line: &str| json::parse_unique(line).expect("a schedule line is JSON");
    let id = utf8(node(
        &named(lines.next().expect("the campaign line")),
        "campaign",
    ));
    let first = named(lines.next().expect("the schedule's first position"));
    let [block, slot, repeat] =
        ["block", "slot", "repeat"].map(|field| json::text(node(&first, field)));
    let scratch = super::fs::canonicalize(&arrange.scratch.0).expect("the scratch path resolves");
    let lacking = |role: &str, case: &str| {
        let transcript = scratch.join(format!("{}.stdout", case.replace("::", "-")));
        let transcript = super::Text::from(transcript.to_str().expect("the path is UTF-8"));
        format!(
            "role {role} uncredited by its run's files: {case} has no standard output \
             transcript at {}: No such file or directory (os error 2)",
            transcript.repr()
        )
    };
    let reason = format!(
        "Refusal: run {id}-request-weighted-idle-x0-b{block}-s{slot}-r{repeat} is uncredited: \
         {}; {}",
        lacking("owner", "net::host_pair_tests::the_owner_serves_the_volume"),
        lacking(
            "client",
            "net::host_pair_tests::hit_gate::the_client_drives_the_open_loop_hit_gate"
        )
    )
    .replace(arrange.dir(), "{dir}");
    let entry = cell(Road::Entry);
    assert_eq!(node(&entry, "verdict"), &text("inconclusive"));
    assert_eq!(node(&entry, "reasons"), &Value::Array(vec![text(&reason)]));
}
