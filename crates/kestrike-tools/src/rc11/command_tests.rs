use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::command;
use crate::environ::Environ;
use crate::python::hexdigest;
use crate::rc11::test_support::{Top, checkout};

fn ran(top: &std::path::Path, args: &[&str], environ: &Environ) -> (u8, String, String) {
    let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(top, &args, environ, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (code, text(out), text(err))
}

#[test]
fn options_prints_the_declared_options_and_a_usage_fault_exits_2() {
    let none = Environ::new();
    assert_eq!(
        ran(&checkout(), &["options"], &none),
        (
            0,
            "-model\nrc11.cat\n-speedcheck\nfalse\n".to_owned(),
            String::new()
        )
    );
    for (args, words) in [
        (
            &["bogus"][..],
            "argument command: invalid choice: 'bogus' (choose from 'options', 'identity', 'judge')",
        ),
        (&[][..], "the following arguments are required: command"),
        (&["judge"][..], "judge needs --evidence"),
        (
            &["identity", "--evidence", "e"][..],
            "identity needs --herd7 and --libdir",
        ),
        (
            &["identity", "--evidence", "e", "--herd7", "h"][..],
            "identity needs --herd7 and --libdir",
        ),
        (&["judge", "--evidence="][..], "judge needs --evidence"),
    ] {
        let (code, out, err) = ran(&checkout(), args, &none);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        assert!(err.starts_with("usage: judge-rc11 "), "{err}");
        assert!(
            err.ends_with(&format!("judge-rc11: error: {words}\n")),
            "{err}"
        );
    }
    let (code, out, _) = ran(&checkout(), &["-h"], &none);
    assert!(code == 0 && out.starts_with("usage: judge-rc11 "));
    let top = Top::new("rc11-options");
    fs::write(
        top.path.join(crate::rc11::EXPECTED),
        "{\"options\": \"ab\"}",
    )
    .expect("writes");
    assert_eq!(ran(&top.path, &["options"], &none).1, "a\nb\n");
    fs::write(top.path.join(crate::rc11::EXPECTED), "{}").expect("writes");
    assert_eq!(
        ran(&top.path, &["options"], &none),
        (2, String::new(), "judge-rc11: 'options'\n".to_owned())
    );
    fs::write(top.path.join(crate::rc11::EXPECTED), "[]").expect("writes");
    assert_eq!(ran(&top.path, &["options"], &none).0, 1);
}

#[test]
fn judge_writes_its_report_and_a_receipt_bound_to_it_and_exits_with_the_report_s_code() {
    let top = Top::new("rc11-command-judge");
    top.evidence_for(&|_, text| text);
    let evidence = top.evidence.display().to_string();
    let args = [
        "judge",
        "--evidence",
        &evidence,
        "--revision",
        "0000000000000000000000000000000000000000",
    ];
    let (code, out, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!((code, err.as_str()), (0, ""));
    let report = fs::read(top.evidence.join("report.json")).expect("the report stands");
    let receipt =
        fs::read_to_string(top.evidence.join("receipt.json")).expect("the receipt stands");
    assert!(receipt.contains(&format!("\"report.json\": \"{}\"", hexdigest(&report))));
    assert!(
        out.starts_with("{\"code\": 0, \"credited\": true, \"reason\": null, \"tests\": {"),
        "{out}"
    );
    top.evidence_for(&|name, text| {
        if name == "L1-both-fences" {
            text.replace("\nNo\n", "\nOk\n")
        } else {
            text
        }
    });
    let (code, _, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!(code, 1);
    assert_eq!(
        err,
        "judge-rc11: L1-both-fences Never needs No with zero positives over a nonempty domain, not Ok 0 3\n"
    );
}

#[test]
fn an_input_the_receipt_cannot_read_or_a_report_the_judge_cannot_write_exits_2() {
    let top = Top::new("rc11-command-ends");
    top.evidence_for(&|_, text| text);
    let evidence = top.evidence.display().to_string();
    let args = [
        "judge",
        "--evidence",
        &evidence,
        "--revision",
        "0000000000000000000000000000000000000000",
    ];
    let (pins, report) = (
        top.evidence.join("pins.txt"),
        top.evidence.join("report.json"),
    );
    let receipt = top.evidence.join("receipt.json");
    fs::remove_file(&pins).expect("removes");
    fs::create_dir(&pins).expect("makes");
    let (code, out, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.starts_with("judge-rc11: [Errno 21] Is a directory: "),
        "{err}"
    );
    assert!(!report.exists() && !receipt.exists());
    fs::remove_dir(&pins).expect("removes");
    fs::write(&pins, "- herd7\n").expect("writes");
    let argv = top
        .evidence
        .join("herd-C0-cutoff-production-pin-first.argv");
    fs::set_permissions(&argv, fs::Permissions::from_mode(0o0)).expect("sets");
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("the unreadable command record is readable to root; that arm is left out");
    } else {
        let (code, _, err) = ran(&top.path, &args, &Environ::new());
        assert_eq!(code, 2);
        assert!(
            err.starts_with("judge-rc11: [Errno 13] Permission denied: "),
            "{err}"
        );
        assert!(!report.exists());
    }
    fs::set_permissions(&argv, fs::Permissions::from_mode(0o644)).expect("sets");
    fs::create_dir(&report).expect("makes");
    let (code, out, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.starts_with("judge-rc11: ") && err.contains("not a regular file"),
        "{err}"
    );
    assert!(!receipt.exists());
}

#[test]
fn identity_follows_includes_and_records_each_digest_and_refuses_a_set_herdlib() {
    let top = Top::new("rc11-identity");
    let libdir = top.evidence.join("lib");
    fs::create_dir(&libdir).expect("makes");
    for (name, text) in [
        ("rc11.cat", "C RC11\ninclude \"cos.cat\"\n"),
        (
            "cos.cat",
            "include \"cos-ok-opt.cat\"\ninclude \"cos-no-opt.cat\"\n",
        ),
        ("cos-ok-opt.cat", "include \"cross.cat\"\n"),
        ("cos-no-opt.cat", "include \"cross.cat\"\n"),
        ("cross.cat", "let x = 0\n"),
        ("stdlib.cat", "let y = 0\n"),
    ] {
        fs::write(libdir.join(name), text).expect("writes");
    }
    let herd = top.evidence.join("herd7");
    crate::fixtures::tests::script(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let written = top.evidence.join("identity");
    let (herd_text, lib_text, out_text) = (
        herd.display().to_string(),
        libdir.display().to_string(),
        written.display().to_string(),
    );
    let args = [
        "identity",
        "--herd7",
        &herd_text,
        "--libdir",
        &lib_text,
        "--evidence",
        &out_text,
    ];
    let environ: Environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
    let (code, out, err) = ran(&top.path, &args, &environ);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        out,
        format!("{{\"identity\": \"{out_text}/identity.json\"}}\n")
    );
    let identity = fs::read_to_string(written.join("identity.json")).expect("reads");
    for name in [
        "cos-no-opt.cat",
        "cos-ok-opt.cat",
        "cos.cat",
        "cross.cat",
        "rc11.cat",
        "stdlib.cat",
    ] {
        assert!(identity.contains(&format!("\"{name}\": ")), "{name}");
    }
    let digest = hexdigest(&fs::read(&herd).expect("reads"));
    let pins = fs::read_to_string(written.join("pins.txt")).expect("reads");
    assert!(pins.starts_with(&format!(
        "- herd7 7.58, Rev: exported; sha256 {digest}\n- library {lib_text}\n"
    )));
    let mut herdlib = environ.clone();
    herdlib.push(("HERDLIB".into(), lib_text.clone().into()));
    let (code, _, err) = ran(&top.path, &args, &herdlib);
    assert_eq!(code, 2);
    assert!(err.contains("HERDLIB is set"), "{err}");
    fs::remove_file(libdir.join("cross.cat")).expect("removes");
    let (code, _, err) = ran(&top.path, &args, &environ);
    assert_eq!(
        (code, err),
        (
            2,
            format!("judge-rc11: the model closure names cross.cat, absent from {lib_text}\n")
        )
    );
}

#[test]
fn a_set_herdlib_is_refused_before_herd7_starts_and_an_empty_one_is_read_as_unset() {
    let top = Top::new("rc11-herdlib");
    let libdir = top.evidence.join("lib");
    fs::create_dir(&libdir).expect("makes");
    for name in ["rc11.cat", "stdlib.cat"] {
        fs::write(libdir.join(name), "let x = 0\n").expect("writes");
    }
    let starts = top.evidence.join("starts");
    let herd = top.evidence.join("herd7");
    crate::fixtures::tests::script(
        &herd,
        &format!(
            "#!/bin/sh\necho started >> '{}'\necho '7.58, Rev: exported'\n",
            starts.display()
        ),
    );
    let written = top.evidence.join("identity");
    let (herd_text, lib_text) = (herd.display().to_string(), libdir.display().to_string());
    let out_text = written.display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd_text,
        "--libdir",
        &lib_text,
        "--evidence",
        &out_text,
    ];
    let set: Environ = vec![("HERDLIB".into(), lib_text.clone().into())];
    let (code, out, err) = ran(&top.path, &args, &set);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "judge-rc11: HERDLIB is set, so herd7 could load a model file outside its library directory\n"
    );
    assert!(!starts.exists() && !written.exists());
    let empty: Environ = vec![("HERDLIB".into(), "".into())];
    let (code, _, err) = ran(&top.path, &args, &empty);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        fs::read_to_string(&starts).expect("herd7 started"),
        "started\n"
    );
    assert!(written.join("identity.json").exists());
}
