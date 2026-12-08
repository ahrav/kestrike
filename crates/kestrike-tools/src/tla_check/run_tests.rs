use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::*;
use crate::paths::tests::Scratch;
use crate::tla_check::recorded_support::{case_of, named, object_of, rows, text_of, top};

pub(in crate::tla_check) fn directory(path: &Path) {
    DirBuilder::new().mode(0o700).create(path).unwrap();
}

pub(in crate::tla_check) fn java(path: &Path, script: &str) -> Environ {
    crate::fixtures::tests::script(&path.join("java"), script);
    vec![("PATH".into(), path.as_os_str().to_owned())]
}

pub(in crate::tla_check) fn printed_line(line: &str) -> String {
    if let Some((name, time)) = line.split_once(" (")
        && name.starts_with("PASS ")
        && time
            .strip_suffix("s)")
            .is_some_and(|value| value.parse::<f64>().is_ok())
    {
        format!("{name} (<seconds>s)\n")
    } else {
        format!("{line}\n")
    }
}

fn failure(error: &RunFailure, output: &Path) -> Object {
    let sentence = error
        .to_string()
        .replace(output.to_str().unwrap(), "<output>");
    let sentence = match sentence.split_once("tlc.log is not UTF-8 (") {
        Some((before, behind)) => {
            let (_, rest) = behind.split_once("); see").unwrap();
            format!("{before}tlc.log is not UTF-8 (<decoder>); see{rest}")
        }
        None => sentence,
    };
    let mut result = Object::new();
    result.insert("class", string(error.class()));
    result.insert("sentence", string(sentence));
    result
}

#[test]
fn each_recorded_run_matches_its_result_progress_and_retained_files() {
    let recording = rows("run_recorded.json", include_str!("run_recorded.json"));
    assert!(!recording.is_empty());
    for row in recording {
        assert_eq!(row.function, "run_case");
        let [name, replaced, script, Value::Integer(workers), files @ ..] = &row.arguments[..]
        else {
            panic!("a case run holds the case, stand-in, workers and optional source files");
        };
        let scratch = Scratch::new("tlc-run");
        let output = scratch.0.join("output");
        directory(&output);
        let (case, source) = match files {
            [files] => {
                let source = scratch.0.join("source");
                directory(&source);
                for (file, value) in object_of(files).iter() {
                    new_file(
                        &source.join(file.to_str().unwrap()),
                        text_of(value).as_bytes(),
                    )
                    .unwrap();
                }
                (case_of(object_of(replaced)), source)
            }
            [] => (named(&[name.clone(), replaced.clone()]), top().join("tla")),
            _ => panic!("a case run has at most one source map"),
        };
        let mut out = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("recording.jar"),
            workers,
            &java(&scratch.0, text_of(script)),
            &mut out,
        );
        let result = match result {
            Ok(mut result) => {
                result.insert("seconds", Value::Null);
                result
            }
            Err(error) => failure(&error, &output),
        };
        let kept = fs::read_dir(output.join(&case.name))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let file = entry.file_name().into_string().unwrap();
                let bytes = fs::read(entry.path()).unwrap();
                let text = if file.ends_with(".tla") {
                    python::hexdigest(&bytes)
                } else {
                    python::hex(&bytes)
                };
                (file, text)
            })
            .collect::<BTreeMap<_, _>>();
        let mut files = Object::new();
        for (file, text) in kept {
            files.insert(file, string(text));
        }
        let mut found = Object::new();
        found.insert("result", Value::Object(result));
        found.insert(
            "stdout",
            string(
                String::from_utf8(out)
                    .unwrap()
                    .lines()
                    .map(printed_line)
                    .collect::<String>(),
            ),
        );
        found.insert("files", Value::Object(files));
        assert_eq!(
            Ok(Value::Object(found)),
            row.result,
            "{}: {script:?}",
            case.name
        );
    }
}

#[test]
fn a_java_deadline_retains_only_the_files_reached_before_it() {
    for stalled in [None, Some("tla2sany.SANY"), Some("tlc2.TLC")] {
        let scratch = Scratch::new("tlc-deadline");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let program = format!(
            "#!/bin/sh\nif [ \"$5\" = '{}' ]; then printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 5; fi\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            stalled.unwrap_or("control"),
            super::super::COMPLETED
        );
        let short = Duration::from_millis(500);
        let limits = Limits {
            sany: if stalled == Some("tla2sany.SANY") {
                short
            } else {
                LIMITS.sany
            },
            tlc: if stalled == Some("tlc2.TLC") {
                short
            } else {
                LIMITS.tlc
            },
            ..LIMITS
        };
        let mut out = Vec::new();
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(&scratch.0, &program),
            &mut out,
            limits,
            None,
        );
        let case_dir = output.join("bounded");
        assert!(case_dir.join("model.cfg").is_file());
        match stalled {
            None => {
                result.unwrap();
                assert!(case_dir.join("tlc.log").is_file());
            }
            Some(name) => {
                assert!(
                    matches!(result, Err(RunFailure::Limit(ref text)) if text.contains(name)),
                    "{result:?}"
                );
                let pid: u32 = fs::read_to_string(case_dir.join("java.pid"))
                    .unwrap()
                    .trim()
                    .parse()
                    .unwrap();
                assert!(
                    matches!(fs::metadata(format!("/proc/{pid}")), Err(error) if error.kind() == io::ErrorKind::NotFound)
                );
                let reached_tlc = name == "tlc2.TLC";
                assert_eq!(case_dir.join("sany.log").is_file(), reached_tlc);
                assert_eq!(case_dir.join("tlc.log").is_file(), reached_tlc);
                assert_eq!(
                    out,
                    if reached_tlc {
                        b"RUN  bounded\n".as_slice()
                    } else {
                        b""
                    }
                );
            }
        }
    }
}

#[test]
fn copying_refuses_a_link_and_an_over_bound_model_before_configuration() {
    for changed in [None, Some("link"), Some("length")] {
        let scratch = Scratch::new("tlc-model");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let model = source.join("M.tla");
        if changed == Some("link") {
            new_file(&scratch.0.join("target"), b"---- MODULE M ----\n====\n").unwrap();
            std::os::unix::fs::symlink(scratch.0.join("target"), model).unwrap();
        } else {
            new_file(&model, b"---- MODULE M ----\n====\n").unwrap();
        }
        let limit = if changed == Some("length") {
            4
        } else {
            LIMITS.model
        };
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(
                &scratch.0,
                "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n",
            ),
            &mut Vec::new(),
            Limits {
                model: limit,
                ..LIMITS
            },
            None,
        );
        match changed {
            None => {
                result.unwrap();
            }
            Some("link") => assert!(
                matches!(result, Err(RunFailure::IoAt { ref path, ref error }) if path == &source.join("M.tla") && error.raw_os_error() == Some(libc::ELOOP))
            ),
            Some("length") => assert!(
                matches!(result, Err(RunFailure::Limit(ref text)) if text == "M.tla is larger than 4 bytes")
            ),
            _ => unreachable!(),
        }
        assert_eq!(
            output.join("bounded/model.cfg").is_file(),
            changed.is_none()
        );
    }
}

#[test]
fn a_log_over_its_bound_cannot_supply_a_case_result() {
    for (log, refusal, kept) in [
        (16, Some("SANY output"), false),
        (64, Some("tlc.log"), true),
        (512, None, true),
    ] {
        let scratch = Scratch::new("tlc-log-bound");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let script = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}' '{}';; *) exit 98;; esac\n",
            super::super::COMPLETED,
            "x".repeat(96)
        );
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(&scratch.0, &script),
            &mut Vec::new(),
            Limits { log, ..LIMITS },
            None,
        );
        if let Some(name) = refusal {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("{name} is larger than {log} bytes")
            );
        } else {
            result.unwrap();
        }
        assert_eq!(output.join("bounded/sany.log").is_file(), kept);
        assert_eq!(output.join("bounded/tlc.log").is_file(), kept);
    }
}
