//! The controls of the replay: each changed document, declaration or observed run fails where the
//! unchanged one passes.

use std::fs;

use kestrike_tools::json::{Object, Value};
use regex::Regex;

use super::state::{Run, State};
use super::{
    CLEAN, FAMILIES, Family, MEMBERS, OVER, PYTHON, RUNNER, STEP, array, checked, member, object,
    over_of, overlay, parsed, probes, replay, string, swept, text,
};

/// `changed` is `document` with `change` applied to its head and its rows.
fn changed(document: &Value, change: impl FnOnce(&mut Object, &mut Vec<Value>)) -> Value {
    let Value::Object(mut document) = document.clone() else {
        panic!("the document is an object");
    };
    let (Some(Value::Object(mut head)), Some(Value::Array(mut rows))) =
        (document.remove("recorded"), document.remove("rows"))
    else {
        panic!("the document holds a head and rows");
    };
    change(&mut head, &mut rows);
    document.insert("recorded", Value::Object(head));
    document.insert("rows", Value::Array(rows));
    Value::Object(document)
}

fn labelled(rows: &[Value], label: &str) -> usize {
    let found = rows.iter().position(|row| match row {
        Value::Object(row) => text(row, "label") == Ok(label),
        _ => false,
    });
    found.unwrap_or_else(|| panic!("the document holds the row {label}"))
}

/// `edited` applies `edit` to the member `key` of the row labelled `label`.
fn edited(rows: &mut [Value], label: &str, key: &str, edit: impl FnOnce(&mut Value)) {
    let Value::Object(row) = &mut rows[labelled(rows, label)] else {
        panic!("a row is an object");
    };
    edit(row.get_mut(key).expect("the row holds the member"));
}

fn refusal(family: &Family, document: &Value) -> String {
    match checked(family, document) {
        Ok(_) => panic!("{}: the changed document passes", family.name),
        Err(sentence) => sentence,
    }
}

/// `flipped` is `id` with another first digit.
fn flipped(id: &str) -> String {
    let first = if id.starts_with('0') { "1" } else { "0" };
    format!("{first}{}", &id[1..])
}

/// `filed` is `document` with `change` applied to the member `key`, an object, of the row labelled
/// `label`.
fn filed(document: &Value, label: &str, key: &str, change: impl FnOnce(&mut Object)) -> Value {
    changed(document, |_, rows| {
        edited(rows, label, key, |member| {
            let Value::Object(member) = member else {
                panic!("{key} is an object");
            };
            change(member);
        });
    })
}

#[test]
fn the_runner_refuses_a_missing_row_a_missing_output_wrong_provenance_and_no_row() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
        let corpus = checked(family, &document).expect("the document is the family's corpus");
        assert_eq!(corpus.rows.len(), family.rows, "{name}");
        let labels: Vec<&str> = corpus.rows.iter().map(|row| row.label).collect();
        let (third, fourth, last) = (labels[2], labels[3], labels[family.rows - 1]);
        let rows = |change: fn(&mut Vec<Value>)| changed(&document, |_, rows| change(rows));
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.remove(2)))),
            format!("{name}: row 2 is {fourth}, where {third} stands")
        );
        assert_eq!(
            refusal(family, &rows(|rows| drop(rows.pop()))),
            format!("{name}: the row {last} is missing")
        );
        assert_eq!(
            refusal(family, &rows(|rows| rows.push(rows[0].clone()))),
            format!("{name}: the row {name}-typecheck stands behind the last")
        );
        assert_eq!(
            refusal(family, &rows(Vec::clear)),
            format!("{name}: the document holds no row")
        );
        let (typecheck, safety) = (format!("{name}-typecheck"), format!("{name}-safety"));
        let (every, stopped) = (
            format!("{name}/every-case"),
            format!("{safety}/runner-term"),
        );
        let outputs = [
            (typecheck.clone(), "results.json".to_owned()),
            (typecheck.clone(), format!("{typecheck}/")),
            (typecheck.clone(), format!("{typecheck}/quint.log")),
            (typecheck.clone(), format!("{typecheck}/tlc.json")),
            (typecheck.clone(), format!("{typecheck}/case.qnt")),
            (typecheck.clone(), format!("{typecheck}/{name}.qnt")),
            (every.clone(), format!("{safety}/tlc.json")),
            (every.clone(), format!("{typecheck}/quint.log")),
            (stopped.clone(), format!("{safety}/_apalache-out/")),
        ];
        for (label, file) in &outputs {
            let unrecorded = filed(&document, label, "files", |files| {
                files.remove(file).expect("the row records the file");
            });
            assert_eq!(
                refusal(family, &unrecorded),
                format!("{label}: the row records no {file}")
            );
        }
        let extra = filed(&document, &typecheck, "files", |files| {
            files.insert(
                format!("{typecheck}/absent.log").as_str(),
                Value::String("".into()),
            );
        });
        assert_eq!(
            refusal(family, &extra),
            format!(
                "{typecheck}: the row records {typecheck}/absent.log, which its start does not write"
            )
        );
        let kept = filed(&document, &safety, "files", |files| {
            files.insert(format!("{safety}/_apalache-out/").as_str(), Value::Null);
        });
        assert_eq!(
            refusal(family, &kept),
            format!(
                "{safety}: the row records {safety}/_apalache-out/, which its start does not write"
            )
        );
        let kind = filed(&document, &typecheck, "files", |files| {
            files.insert(format!("{typecheck}/tlc.json").as_str(), Value::Null);
        });
        assert_eq!(
            refusal(family, &kind),
            format!("{typecheck}: {typecheck}/tlc.json records Null")
        );
        let digest = filed(&document, &typecheck, "files", |files| {
            let model = format!("{typecheck}/case.qnt");
            let digest = files
                .get(&model)
                .expect("the row records the instance")
                .clone();
            files.insert(format!("{typecheck}/tlc.json").as_str(), digest);
        });
        assert_eq!(
            refusal(family, &digest),
            format!("{typecheck}: the row records {typecheck}/tlc.json as another kind")
        );
        let member_added = changed(&document, |_, rows| {
            let Value::Object(row) = &mut rows[0] else {
                panic!("a row is an object");
            };
            row.insert("note", Value::Null);
        });
        assert_eq!(
            refusal(family, &member_added),
            format!("{typecheck}: the row holds other members than its {MEMBERS}")
        );
        let outside = changed(&document, |_, rows| {
            edited(rows, &typecheck, "cases", |cases| {
                *cases = Value::Array(vec![Value::String("../outside".into())]);
            });
        });
        assert_eq!(
            refusal(family, &outside),
            format!("{typecheck}: \"../outside\" is no file name")
        );
        let head = |key: &'static str, value: &str| {
            let value = Value::String(value.into());
            refusal(
                family,
                &changed(&document, |head, _| head.insert(key, value)),
            )
        };
        let recorded = object(member(object(&document).unwrap(), "recorded").unwrap()).unwrap();
        assert_eq!(
            head("blob", &flipped(RUNNER)),
            format!(
                "the run recording names the runner's blob {}, where {RUNNER} stands",
                flipped(RUNNER)
            )
        );
        assert_eq!(
            head("commit", &flipped(family.recorded)),
            format!(
                "the rows were recorded at {}, where {} stands",
                flipped(family.recorded),
                family.recorded
            )
        );
        let second = |commit: Option<&str>| {
            format!(
                "the rows name the second commit {commit:?}, where {:?} stands",
                family.over
            )
        };
        match family.over {
            Some(over) => {
                let bare = changed(&document, |head, _| {
                    head.remove("over").expect("the head names a second commit");
                });
                assert_eq!(refusal(family, &bare), second(None));
                let other = flipped(over);
                let moved = changed(&document, |head, _| {
                    let Some(Value::Object(over)) = head.get_mut("over") else {
                        panic!("the head names a second commit");
                    };
                    over.insert("commit", Value::String(other.as_str().into()));
                });
                assert_eq!(refusal(family, &moved), second(Some(&other)));
            }
            None => {
                let added = changed(&document, |head, _| {
                    let mut over = Object::new();
                    over.insert("commit", Value::String(OVER.into()));
                    head.insert("over", Value::Object(over));
                });
                assert_eq!(refusal(family, &added), second(Some(OVER)));
            }
        }
        assert_eq!(
            head("python", "3.9.24"),
            format!("the rows were recorded under another Python than {PYTHON}")
        );
        assert_eq!(head("recorder", " "), "recorded.recorder is empty");
        let marked = format!("# {CLEAN}\n");
        let cut = format!("{}'over'\n", text(recorded, "recorder").unwrap());
        for other in [marked, cut] {
            assert_eq!(
                head("recorder", &other),
                "recorded.recorder is another text than the family's recorder"
            );
        }
        for key in ["quint", "java", "launcher"] {
            let body = format!("{}true\n", text(recorded, key).unwrap());
            assert_eq!(
                head(key, &body),
                format!("recorded.{key} is not the replay's stand-in")
            );
        }
        let model = format!("{} ", text(recorded, "model").unwrap());
        assert!(head("model", &model).starts_with("recorded.model is blob "));
        for path in [
            format!("quint/{name}_check.py"),
            format!("quint/{name}.qnt"),
        ] {
            let other = changed(&document, |head, _| {
                let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
                    panic!("the head holds blobs");
                };
                let id = flipped(string(blobs.get(&path).unwrap()).unwrap());
                blobs.insert(path.as_str(), Value::String(id.as_str().into()));
            });
            let sentence = refusal(family, &other);
            assert!(
                sentence.starts_with(&format!("{path} is recorded as blob ")),
                "{sentence}"
            );
        }
    }
}

#[test]
fn a_head_whose_over_or_command_disagrees_with_its_base_or_blobs_is_refused() {
    let family = &FAMILIES[2];
    let document = parsed(family);
    assert!(checked(family, &document).is_ok());
    let over = |change: &dyn Fn(&mut Object)| {
        refusal(
            family,
            &changed(&document, |head, _| {
                let Some(Value::Object(over)) = head.get_mut("over") else {
                    panic!("the head names a second commit");
                };
                change(over);
            }),
        )
    };
    let blob = |over: &mut Object, path: &str, id: &str| {
        let Some(Value::Object(blobs)) = over.get_mut("blobs") else {
            panic!("the head's over names blobs");
        };
        blobs.insert(path, Value::String(id.into()));
    };
    let head = object(member(object(&document).unwrap(), "recorded").unwrap()).unwrap();
    let named = object(member(object(member(head, "over").unwrap()).unwrap(), "blobs").unwrap());
    let named = named.unwrap();
    let (model, joins) = ("quint/watermark.qnt", "quint/joins.qnt");
    let (own, laid) = (text(named, model).unwrap(), text(named, joins).unwrap());
    let invoked = "recorded.command is not the invocation that the head's commit and over give";
    assert_eq!(
        over(&|over| blob(over, model, &flipped(own))),
        format!(
            "over.blobs names {model} as blob {}, where the head's blobs name {own}",
            flipped(own)
        )
    );
    assert_eq!(over(&|over| blob(over, joins, &flipped(laid))), invoked);
    let stated = text(head, "command").unwrap();
    let agreed = changed(&document, |head, _| {
        let command = stated.replace(laid, &flipped(laid));
        head.insert("command", Value::String(command.as_str().into()));
        let Some(Value::Object(over)) = head.get_mut("over") else {
            panic!("the head names a second commit");
        };
        blob(over, joins, &flipped(laid));
    });
    assert_eq!(
        refusal(family, &agreed),
        "over.blobs is not the sweep recording's"
    );
    assert_eq!(
        over(&|over| over.insert("changed", Value::Array(vec![Value::String(model.into())]))),
        "over.changed is not the sweep recording's"
    );
    let other = flipped(family.recorded);
    for (key, value) in [
        ("commit", Value::String(other.as_str().into())),
        ("paths", Value::Array(vec![Value::String(model.into())])),
    ] {
        let mut moved = swept().unwrap().clone();
        moved.insert(key, value);
        assert_eq!(
            overlay(family, head, &moved),
            Err(format!("over.{key} is not the sweep recording's"))
        );
    }
    let command = |value: &str| {
        let value = Value::String(value.into());
        refusal(
            family,
            &changed(&document, |head, _| head.insert("command", value)),
        )
    };
    assert_eq!(
        command(&stated.replace("passes on the tree", "is lifted on the tree")),
        invoked
    );
    assert_eq!(
        command(&stated.replace(family.recorded, &flipped(family.recorded))),
        invoked
    );
    assert_eq!(
        over(&|over| over.insert("step", Value::String("step 5 of command".into()))),
        format!("over.step reads \"step 5 of command\", where {STEP:?} writes the member")
    );
    assert_eq!(
        over(&|over| over.insert(
            "changed",
            Value::Array(vec![Value::String("quint/window.qnt".into())])
        )),
        "over.changed names quint/window.qnt, which over.paths does not list"
    );
    assert_eq!(
        over(&|over| {
            let Some(Value::Object(blobs)) = over.get_mut("blobs") else {
                panic!("the head's over names blobs");
            };
            blobs.remove(joins);
        }),
        "over.blobs names other paths than over.paths"
    );
    assert_eq!(
        over(&|over| over.insert("tree", Value::String(flipped(own).as_str().into()))),
        "recorded.over holds other members than its five"
    );
    let recorder = text(head, "recorder").unwrap();
    let unchecked = changed(&document, |head, _| {
        let recorder = recorder.replace(CLEAN, "if False:");
        head.insert("recorder", Value::String(recorder.as_str().into()));
    });
    assert_eq!(
        refusal(family, &unchecked),
        "recorded.recorder holds no check of a clean checkout"
    );
    let writing = changed(&document, |head, _| {
        let recorder = format!("{recorder}\nhead[\"over\"] = OVER\n");
        head.insert("recorder", Value::String(recorder.as_str().into()));
    });
    assert_eq!(
        refusal(family, &writing),
        "recorded.recorder writes a member over"
    );
}

#[test]
fn the_sweep_recording_s_over_is_read_once_and_a_recording_without_one_is_refused() {
    let first = swept().expect("the sweep recording holds its over");
    let second = swept().expect("the sweep recording holds its over");
    assert!(std::ptr::eq(first, second));
    for (recording, sentence) in [
        ("[]", "the sweep recording is no JSON object"),
        (
            "{\"recorded\": 1, \"recorded\": 2}",
            "the sweep recording is no JSON object",
        ),
        ("{}", "the sweep recording holds no head"),
        ("{\"recorded\": []}", "the sweep recording holds no head"),
        (
            "{\"recorded\": {}}",
            "the sweep recording's head holds no over",
        ),
        (
            "{\"recorded\": {\"over\": []}}",
            "the sweep recording's head holds no over",
        ),
    ] {
        assert_eq!(over_of(recording), Err(sentence.into()), "{recording}");
    }
}

/// `reports` is the member `reports` of the row labelled `label`.
fn reports(document: &Value, label: &str) -> Object {
    let rows = array(object(document).unwrap(), "rows").unwrap();
    let row = object(&rows[labelled(rows, label)]).unwrap();
    object(member(row, "reports").unwrap()).unwrap().clone()
}

#[test]
fn a_row_whose_report_status_or_selector_is_not_its_probe_s_is_refused() {
    for family in &FAMILIES {
        let name = family.name;
        let document = parsed(family);
        let (typecheck, safety) = (format!("{name}-typecheck"), format!("{name}-safety"));
        let probe = |label: &str| {
            format!("{label}: the row's report, status or selector is not its probe's")
        };
        let start =
            |label: &str| format!("{label}: the row starts other cases, other reports or a probe");
        let label = format!("{typecheck}/error-word");
        let status = filed(&document, &label, "reports", |reports| {
            let Some(Value::Array(pair)) = reports.get_mut(&typecheck) else {
                panic!("the report is a pair");
            };
            assert_eq!(pair[1], Value::Null, "{name}");
            pair[1] = Value::Integer(1u64.into());
        });
        assert_eq!(refusal(family, &status), probe(&label));
        for (from, to) in [
            ("second-terminal", "no-marker"),
            ("zero-states", "unreported-states"),
            ("violated", "exit-1"),
        ] {
            let (from, to) = (format!("{safety}/{from}"), format!("{safety}/{to}"));
            let copy = reports(&document, &from);
            assert_ne!(copy, reports(&document, &to), "{name}");
            let copied = changed(&document, |_, rows| {
                edited(rows, &to, "reports", |reports| {
                    *reports = Value::Object(copy)
                });
            });
            assert_eq!(refusal(family, &copied), probe(&to));
            let whole = changed(&document, |_, rows| {
                let at = labelled(rows, &to);
                let Value::Object(mut donor) = rows[labelled(rows, &from)].clone() else {
                    panic!("a row is an object");
                };
                for key in ["label", "rule"] {
                    let kept = object(&rows[at]).unwrap().get(key).unwrap().clone();
                    donor.insert(key, kept);
                }
                rows[at] = Value::Object(donor);
            });
            assert_eq!(refusal(family, &whole), probe(&to));
        }
        for (suffix, selector) in [
            ("killed", "term"),
            ("killed", "kill\0"),
            ("exit-124", "kill"),
        ] {
            let label = format!("{safety}/{suffix}");
            let selected = changed(&document, |_, rows| {
                edited(rows, &label, "probe", |probe| {
                    *probe = Value::String(selector.into())
                });
            });
            assert_eq!(refusal(family, &selected), probe(&label));
        }
        let label = format!("{safety}/queue");
        let second = filed(&document, &label, "reports", |reports| {
            let report = reports
                .get(&safety)
                .expect("the row reports its case")
                .clone();
            reports.insert(typecheck.as_str(), report);
        });
        assert_eq!(refusal(family, &second), probe(&label));
        let none = filed(&document, &label, "reports", |reports| {
            reports.remove(&safety).expect("the row reports its case");
        });
        assert_eq!(refusal(family, &none), probe(&label));
        let passing = filed(&document, &safety, "reports", |reports| {
            let Some(Value::Array(pair)) = reports.get_mut(&safety) else {
                panic!("the report is a pair");
            };
            pair[0] = Value::String(format!("{}\n", string(&pair[0]).unwrap()).as_str().into());
        });
        assert_eq!(refusal(family, &passing), start(&safety));
        let selected = changed(&document, |_, rows| {
            edited(rows, &safety, "probe", |probe| {
                *probe = Value::String("term".into())
            });
        });
        assert_eq!(refusal(family, &selected), start(&safety));
        let every = format!("{name}/every-case");
        let fewer = filed(&document, &every, "reports", |reports| {
            reports
                .remove(&typecheck)
                .expect("the row reports each case");
        });
        assert_eq!(refusal(family, &fewer), start(&every));
    }
}

#[test]
fn a_declaration_of_another_command_outcome_member_or_trace_length_is_refused() {
    let family = &FAMILIES[1];
    let name = family.name;
    assert!(probes::declared(name, family.declared).is_ok());
    let typecheck = "saturation-typecheck";
    let mutant = "saturation-mutant-grace-release";
    for (from, to, sentence) in [
        (
            r#""expected": "ok""#,
            r#""expected": "oki""#,
            format!("{typecheck}: \"oki\" is no outcome"),
        ),
        (
            r#""command": "typecheck""#,
            r#""command": "simulate""#,
            format!("{typecheck}: \"simulate\" is no command of the replay"),
        ),
        (
            r#""depth": null"#,
            r#""depth": 4"#,
            format!("{typecheck}: the case declares depth"),
        ),
        (
            r#""lasso": false"#,
            r#""lasso": true"#,
            format!("{typecheck}: the case declares lasso"),
        ),
        (
            r#""trace": 2"#,
            r#""trace": 1"#,
            format!("{mutant}: 1 is no trace length"),
        ),
        (
            r#""trace": 2"#,
            r#""trace": 65536"#,
            format!("{mutant}: 65536 is no trace length"),
        ),
        (
            r#""trace": 2"#,
            r#""trace": 18446744073709551615"#,
            format!("{mutant}: 18446744073709551615 is no trace length"),
        ),
        (
            r#""name": "saturation-safety""#,
            r#""name": "saturation-search""#,
            format!("{name}: the first case of the form Safety is not {name}-safety"),
        ),
    ] {
        let altered = family.declared.replacen(from, to, 1);
        assert_ne!(altered, family.declared, "{from}");
        let refused = probes::declared(name, &altered).map(|_| ());
        assert_eq!(refused, Err(sentence), "{to}");
    }
}

/// `rewritten` is `run` with the first match of `pattern` in its `results.json` replaced by `to`,
/// in which `${1}` stands for the pattern's first group.
fn rewritten(run: &Run, pattern: &str, to: &str) -> Run {
    let mut run = run.clone();
    let record = run
        .files
        .get_mut("results.json")
        .expect("the run wrote a record");
    let text = String::from_utf8(record.take().expect("the record is a file")).unwrap();
    let altered = Regex::new(pattern).unwrap().replace(&text, to);
    assert_ne!(altered, text, "{pattern}");
    *record = Some(altered.into_owned().into_bytes());
    run
}

/// The control of the replay itself, on the watermark rows: each changed document and each changed
/// observation fails where its unchanged row passes on the same state.
#[test]
fn an_altered_verdict_a_removed_refusal_row_and_an_unwritten_output_each_fail_the_replay() {
    let family = &FAMILIES[2];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let (safety, violated) = ("watermark-safety", "watermark-safety/violated");
    let traced = "watermark-run-restart-keeps-the-mark-from-empty-mark";
    for label in [safety, violated, traced] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
    assert_eq!(
        replay(&corpus, &state, Some("watermark-absent")),
        Err("the replay executed no row".into())
    );
    let record = |label: &'static str, from: &'static str, to: &'static str| {
        filed(&document, label, "files", |files| {
            let text = string(files.get("results.json").unwrap()).unwrap();
            let altered = text.replace(from, to);
            assert_ne!(altered, text, "{label}: the record holds {from}");
            files.insert("results.json", Value::String(altered.as_str().into()));
        })
    };
    let dynamic = [
        (
            safety,
            record(safety, r#""returncode": 0"#, r#""returncode": 1"#),
        ),
        (
            safety,
            record(safety, r#""complete": true"#, r#""complete": false"#),
        ),
        (violated, record(violated, "(exit 1)", "(exit 0)")),
        (traced, record(traced, r#""trace": 4"#, r#""trace": 6"#)),
    ];
    for (label, altered) in &dynamic {
        let corpus = checked(family, altered).expect("the altered record passes the head's check");
        assert_eq!(
            replay(&corpus, &state, Some(label)),
            Err(format!("{label}: the output results.json differs"))
        );
    }
    let passed = changed(&document, |_, rows| {
        edited(rows, safety, "stdout", |stdout| {
            let text = string(stdout).unwrap().replace("PASS ", "FAIL ");
            *stdout = Value::String(text.as_str().into());
        });
    });
    let altered = checked(family, &passed).expect("the altered output passes the head's check");
    let differs = replay(&altered, &state, Some(safety)).unwrap_err();
    assert!(
        differs.starts_with("watermark-safety: standard output differs: "),
        "{differs}"
    );
    let exit = changed(&document, |_, rows| {
        edited(rows, safety, "exit", |exit| {
            *exit = Value::Integer(1u64.into())
        });
    });
    assert_eq!(
        refusal(family, &exit),
        "watermark-safety: the row records no passing start"
    );
    let ok = "expected a completed check without violation";
    let verdict = changed(&document, |_, rows| {
        edited(rows, violated, "refusal", |refusal| {
            let Value::Array(pair) = refusal else {
                panic!("the refusal is a pair");
            };
            pair[1] = Value::String(format!("watermark-safety: {ok} (exit 0)").as_str().into());
        });
    });
    assert_eq!(
        refusal(family, &verdict),
        format!(
            "{violated}: the row records another end than exit 1 with RuntimeError: watermark-safety: {ok} (exit 1)"
        )
    );
    let unreached = "watermark-reach-witnessRead/unreached";
    let at = labelled(
        array(object(&document).unwrap(), "rows").unwrap(),
        unreached,
    );
    let next = corpus.rows[at + 1].label;
    let removed = changed(&document, |_, rows| drop(rows.remove(at)));
    assert_eq!(
        refusal(family, &removed),
        format!("watermark: row {at} is {next}, where {unreached} stands")
    );
    replay(&corpus, &state, Some(unreached)).expect("the unchanged refusal row passes");
}

/// Each comparison of an observed run fails for one changed observation: the unchanged run of a
/// row passes, and the same run with one member altered is refused with that member's sentence.
#[test]
fn an_altered_exit_stream_file_marker_port_seconds_or_date_of_a_run_fails_its_comparison() {
    let family = &FAMILIES[2];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::new(&corpus);
    let row = |label: &str| {
        let found = corpus.rows.iter().find(|row| row.label == label);
        found.unwrap_or_else(|| panic!("the corpus holds the row {label}"))
    };
    let safety = row("watermark-safety");
    let run = state.start(safety).expect("the row starts");
    assert_eq!(state.compared(safety, &run), Ok(()));
    let refused = |run: &Run| state.compared(safety, run).unwrap_err();
    let with = |change: fn(&mut Run)| {
        let mut altered = run.clone();
        change(&mut altered);
        altered
    };
    assert_eq!(
        refused(&with(|run| run.code = Some(1))),
        "the exit is Some(1), recorded 0"
    );
    assert_eq!(
        refused(&with(|run| run.stderr.push_str("quint-check: late\n"))),
        "standard error differs: \"quint-check: late\\n\""
    );
    for (file, sentence) in [
        ("watermark-safety/case.qnt", "differs"),
        ("watermark-safety/quint.log", "differs"),
        ("watermark-safety/tlc.json", "differs"),
    ] {
        let mut altered = run.clone();
        let bytes = altered.files.get_mut(file).expect("the run wrote the file");
        bytes.as_mut().expect("the entry is a file").push(b'\n');
        assert_eq!(refused(&altered), format!("the output {file} {sentence}"));
    }
    assert_eq!(
        refused(&with(|run| drop(
            run.files.remove("watermark-safety/tlc.json")
        ))),
        "the output watermark-safety/tlc.json is missing"
    );
    assert_eq!(
        refused(&with(|run| {
            run.files
                .insert("watermark-safety/absent.log".into(), Some(Vec::new()));
        })),
        "the output watermark-safety/absent.log is not recorded"
    );
    assert_eq!(
        refused(&with(|run| {
            run.files
                .insert("watermark-safety/_apalache-out/".into(), None);
        })),
        "the output watermark-safety/_apalache-out/ is not recorded"
    );
    let port = r#""port": [0-9]+"#;
    let endpoint = "the port 0 is not the endpoint of the command and the log";
    assert_eq!(
        refused(&rewritten(&run, port, r#""port": 0"#)),
        format!("watermark-safety: {endpoint}")
    );
    let other = refused(&rewritten(&run, port, r#""port": 65536"#));
    assert!(
        other.ends_with("is not the endpoint of the command and the log"),
        "{other}"
    );
    let seconds = refused(&rewritten(
        &run,
        r#""seconds": [0-9.]+"#,
        r#""seconds": -1.0"#,
    ));
    assert!(
        seconds.starts_with("watermark-safety: the seconds Float(-1.0) are not those of the line "),
        "{seconds}"
    );
    let seconds = refused(&rewritten(
        &run,
        r#""seconds": [0-9.]+"#,
        r#""seconds": 4096.5"#,
    ));
    assert!(
        seconds
            .starts_with("watermark-safety: the seconds Float(4096.5) are not those of the line "),
        "{seconds}"
    );
    for date in [
        "today",
        "2026-02-31T25:00:00+00:00",
        "2026-12-08T23:31:02.123456+01:00",
    ] {
        let altered = rewritten(&run, r#""date": "[^"]+""#, &format!(r#""date": "{date}""#));
        assert_eq!(
            refused(&altered),
            format!("the date {date:?} is no time in UTC")
        );
    }
    for date in [
        "2024-02-29T23:59:59+00:00",
        "2026-12-08T23:31:02.123456+00:00",
    ] {
        let altered = rewritten(&run, r#""date": "[^"]+""#, &format!(r#""date": "{date}""#));
        assert_eq!(state.compared(safety, &altered), Ok(()), "{date}");
    }
    let mut logged = run.clone();
    let log = logged.files.get_mut("watermark-safety/quint.log").unwrap();
    let text = String::from_utf8(log.take().unwrap()).unwrap();
    let altered = Regex::new("arg=127.0.0.1:[0-9]+")
        .unwrap()
        .replace(&text, "arg=127.0.0.1:0");
    assert_ne!(altered, text);
    *log = Some(altered.into_owned().into_bytes());
    assert_eq!(
        refused(&logged),
        "watermark-safety/quint.log names the endpoint \"127.0.0.1:0\""
    );
    let unpassed = with(|run| run.stdout = run.stdout.replace("PASS ", "PASSED "));
    assert!(refused(&unpassed).starts_with("standard output differs: "));
    let marker = state.dir.join("python-started");
    fs::write(&marker, "").expect("the marker is written");
    assert_eq!(refused(&run), "the run started python3");
    fs::remove_file(&marker).expect("the marker is removed");
    std::os::unix::fs::symlink("absent", &marker).expect("the link is made");
    assert_eq!(refused(&run), "the run started python3");
    fs::remove_file(&marker).expect("the link is removed");
    assert_eq!(state.compared(safety, &run), Ok(()));
    let every = row("watermark/every-case");
    let together = state.start(every).expect("the row starts");
    assert_eq!(state.compared(every, &together), Ok(()));
    for file in ["watermark-typecheck/quint.log", "watermark-safety/tlc.json"] {
        let mut altered = together.clone();
        let bytes = altered.files.get_mut(file).expect("the run wrote the file");
        bytes.as_mut().expect("the entry is a file").push(b'\n');
        assert_eq!(
            state.compared(every, &altered),
            Err(format!("the output {file} differs"))
        );
    }
    let second = r#"(?s)("port": [0-9]+.*?"port": )[0-9]+"#;
    let swapped = rewritten(&together, second, "${1}1");
    let refused = state.compared(every, &swapped).unwrap_err();
    assert!(
        refused.ends_with("the port 1 is not the endpoint of the command and the log"),
        "{refused}"
    );
}

/// A state whose path holds a quote, a backslash and a character outside ASCII stands in
/// `results.json` in the spelling of a JSON string, and the comparison marks it there as it marks
/// the path's own text in the streams and the logs.
#[test]
fn a_state_path_that_json_escapes_is_marked_in_the_record() {
    let family = &FAMILIES[1];
    let document = parsed(family);
    let corpus = checked(family, &document).expect("the document is the family's corpus");
    let state = State::named(&corpus, "quint-replay-report-é\"\\-");
    let path = state.dir.to_str().expect("the state's path is text");
    assert!(path.contains("é\"\\"), "{path}");
    for label in [
        "saturation-typecheck",
        "saturation-safety",
        "saturation-safety/queue",
    ] {
        assert_eq!(replay(&corpus, &state, Some(label)), Ok(1), "{label}");
    }
}
