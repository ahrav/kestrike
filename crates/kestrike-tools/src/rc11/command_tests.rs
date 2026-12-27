use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

use super::command;
use crate::environ::Environ;
use crate::python::hexdigest;
use crate::rc11::AARCH64;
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
            "argument command: invalid choice: 'bogus' (choose from 'options', 'identity', 'judge', 'derive')",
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
        (
            &["derive", "--evidence", "e"][..],
            "derive needs --revision",
        ),
        (
            &["derive", "--revision", "r"][..],
            "derive needs --evidence",
        ),
        (
            &["bogus", "-h"][..],
            "argument command: invalid choice: 'bogus' (choose from 'options', 'identity', 'judge', 'derive')",
        ),
        (
            &["--evidence", "e", "bogus"][..],
            "argument command: invalid choice: 'bogus' (choose from 'options', 'identity', 'judge', 'derive')",
        ),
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
    // SAFETY: `geteuid` takes no argument, reads no memory of the caller and cannot fail.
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
fn identity_follows_includes_and_records_each_digest() {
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
fn identity_refuses_a_closure_file_whose_include_stands_outside_the_form_it_reads() {
    let top = Top::new("rc11-include");
    let libdir = top.evidence.join("lib");
    fs::create_dir(&libdir).expect("makes");
    fs::write(libdir.join("stdlib.cat"), "let y = 0\n").expect("writes");
    fs::write(libdir.join("cross.cat"), "let x = 0\n").expect("writes");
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
    for (model, line) in [
        ("let a = 0 include \"cross.cat\"\n", 1),
        ("C RC11\ninclude (* held *) \"cross.cat\"\n", 2),
        ("C RC11\n\ninclude \"\"\n", 3),
        ("include \"cross.cat\" include \"stdlib.cat\"\n", 1),
        ("include \"cross.cat\"\n(* include \"stdlib.cat\" *)\n", 2),
        ("let a = 0include \"cross.cat\"\n", 1),
        ("C RC11\nlet b = po^-1include \"cross.cat\"\n", 2),
    ] {
        fs::write(libdir.join("rc11.cat"), model).expect("writes");
        let (code, out, err) = ran(&top.path, &args, &environ);
        assert_eq!((code, out.as_str()), (2, ""), "{model:?}: {err}");
        assert_eq!(
            err,
            format!(
                "judge-rc11: the closure file rc11.cat holds the word include at line {line} \
                 outside an `include \"NAME\"` at a line's start\n"
            ),
            "{model:?}"
        );
        assert!(!written.exists(), "{model:?}");
    }
    fs::write(libdir.join("rc11.cat"), "include \"cross.cat\"\n").expect("writes");
    fs::write(
        libdir.join("cross.cat"),
        "let x = 0\nlet y = 0 include \"stdlib.cat\"\n",
    )
    .expect("writes");
    let (code, out, err) = ran(&top.path, &args, &environ);
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
    assert_eq!(
        err,
        "judge-rc11: the closure file cross.cat holds the word include at line 2 outside an \
         `include \"NAME\"` at a line's start\n"
    );
    assert!(!written.exists());
    fs::write(libdir.join("cross.cat"), "let x = 0\n").expect("writes");
    let read = "C RC11\n  include \"cross.cat\"\nlet included = 0\ninclude\n  \"include.cat\"\n";
    fs::write(libdir.join("rc11.cat"), read).expect("writes");
    fs::write(libdir.join("include.cat"), "let z = 0\n").expect("writes");
    let (code, _, err) = ran(&top.path, &args, &environ);
    assert_eq!((code, err.as_str()), (0, ""));
    let identity = fs::read_to_string(written.join("identity.json")).expect("reads");
    for name in ["cross.cat", "include.cat", "rc11.cat", "stdlib.cat"] {
        assert!(identity.contains(&format!("\"{name}\": ")), "{name}");
    }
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

struct Broken;

impl std::io::Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn judge_and_derive_end_with_the_script_s_exits_on_each_kind_of_input() {
    let top = Top::new("rc11-command-ends-2");
    top.evidence_for(&|name, text| {
        if name == "L1-both-fences" {
            text.replace("\nNo\n", "\nOk\n")
        } else {
            text
        }
    });
    let evidence = top.evidence.display().to_string();
    let none = Environ::new();
    let (code, out, _) = ran(
        &top.path,
        &["judge", "--evidence", &evidence, "--revision=--"],
        &none,
    );
    assert_eq!((code, out.is_empty()), (1, false));
    let receipt = fs::read_to_string(top.evidence.join("receipt.json")).expect("reads");
    assert!(receipt.contains("\"revision\": null"), "{receipt}");
    let args: Vec<std::ffi::OsString> = [
        "judge",
        "--evidence",
        &evidence,
        "--revision",
        &"0".repeat(40),
    ]
    .iter()
    .map(Into::into)
    .collect();
    let mut err = Vec::new();
    let code = command(&top.path, &args, &none, &mut Broken, &mut err);
    let err = String::from_utf8(err).expect("UTF-8");
    assert_eq!(code, 120);
    assert!(err.ends_with("judge-rc11: L1-both-fences Never needs No with zero positives over a nonempty domain, not Ok 0 3\n"), "{err}");
    let (code, out, err) = ran(
        &top.path,
        &["derive", "--evidence", &evidence, "--revision", "r"],
        &none,
    );
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(
        out.starts_with("{\"receipt\": {") && out.contains("\"report\": {\"code\": 1,"),
        "{out}"
    );
    top.evidence_for(&|_, text| text);
    let linked = top.evidence.join("checkout");
    std::os::unix::fs::symlink(&top.path, &linked).expect("links");
    let moved = |to: &std::path::Path| {
        for entry in fs::read_dir(&top.evidence).expect("lists") {
            let path = entry.expect("lists").path();
            if path.extension().is_some_and(|kind| kind == "argv") {
                let text = fs::read_to_string(&path).expect("reads");
                let held = text.replace(&top.path.display().to_string(), &to.display().to_string());
                fs::write(&path, held).expect("writes");
            }
        }
    };
    moved(&linked);
    let (code, _, err) = ran(
        &top.path,
        &["judge", "--evidence", &evidence, "--revision", "r"],
        &none,
    );
    assert_eq!((code, err.as_str()), (0, ""));
    fs::remove_file(&linked).expect("removes");
    std::os::unix::fs::symlink(&linked, &linked).expect("links");
    fs::remove_file(top.evidence.join("report.json")).expect("removes");
    let (code, out, err) = ran(
        &top.path,
        &["judge", "--evidence", &evidence, "--revision", "r"],
        &none,
    );
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.starts_with("judge-rc11: symlink loop from "), "{err}");
    assert!(!top.evidence.join("report.json").exists());
}

#[test]
fn identity_without_a_declared_model_exits_1() {
    let top = Top::new("rc11-no-model");
    let declared = fs::read_to_string(top.path.join(crate::rc11::EXPECTED)).expect("reads");
    fs::write(
        top.path.join(crate::rc11::EXPECTED),
        declared.replacen("\"model\"", "\"unused\"", 1),
    )
    .expect("writes");
    let herd = top.evidence.join("herd7");
    crate::fixtures::tests::script(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let (herd, out) = (
        herd.display().to_string(),
        top.evidence.join("identity").display().to_string(),
    );
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        "/nonexistent",
        "--evidence",
        &out,
    ];
    let (code, _, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!((code, err.as_str()), (1, "judge-rc11: 'model'\n"));
}

#[test]
fn identity_on_a_litmus_directory_it_cannot_look_up_exits_2_and_writes_nothing() {
    // SAFETY: `geteuid` takes no argument, reads no memory of the caller and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("a directory of mode 0 is searchable to root; the case is left out");
        return;
    }
    let top = Top::new("rc11-identity-lookup");
    let libdir = top.evidence.join("lib");
    fs::create_dir(&libdir).expect("makes");
    for name in ["rc11.cat", "stdlib.cat"] {
        fs::write(libdir.join(name), "let x = 0\n").expect("writes");
    }
    let herd = top.evidence.join("herd7");
    crate::fixtures::tests::script(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let litmus = top.path.join(crate::rc11::LITMUS);
    let locked = top.path.join("locked");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&locked)
        .expect("makes");
    let moved = locked.join("litmus");
    fs::rename(&litmus, &moved).expect("moves");
    std::os::unix::fs::symlink(&moved, &litmus).expect("links");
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
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o0)).expect("sets");
    let looked_up = ran(&top.path, &args, &Environ::new());
    let held = written.exists();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("sets");
    assert_eq!(
        looked_up,
        (
            2,
            String::new(),
            format!(
                "judge-rc11: [Errno 13] Permission denied: '{}'\n",
                litmus.display()
            )
        )
    );
    assert!(!held);
    fs::set_permissions(&moved, fs::Permissions::from_mode(0o0)).expect("sets");
    let scanned = ran(&top.path, &args, &Environ::new());
    fs::set_permissions(&moved, fs::Permissions::from_mode(0o700)).expect("sets");
    assert_eq!((scanned.0, scanned.2.as_str()), (0, ""));
    let identity = fs::read_to_string(written.join("identity.json")).expect("reads");
    assert!(identity.contains("\"tests\": {}"), "{identity}");
}

#[test]
fn judge_on_an_identity_json_it_cannot_read_exits_2_with_the_error_and_writes_nothing() {
    // SAFETY: `geteuid` takes no argument, reads no memory of the caller and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("a file of mode 0 is readable to root; the case is left out");
        return;
    }
    let top = Top::new("rc11-command-unreadable-identity");
    top.evidence_for(&|_, text| text);
    let evidence = top.evidence.display().to_string();
    let args = [
        "judge",
        "--evidence",
        &evidence,
        "--revision",
        "0000000000000000000000000000000000000000",
    ];
    let identity = top.evidence.join("identity.json");
    let (report, receipt) = (
        top.evidence.join("report.json"),
        top.evidence.join("receipt.json"),
    );
    fs::set_permissions(&identity, fs::Permissions::from_mode(0o0)).expect("sets");
    let unreadable = ran(&top.path, &args, &Environ::new());
    let written = (report.exists(), receipt.exists());
    fs::set_permissions(&identity, fs::Permissions::from_mode(0o644)).expect("sets");
    assert_eq!(
        unreadable,
        (
            2,
            String::new(),
            format!(
                "judge-rc11: [Errno 13] Permission denied: '{}'\n",
                identity.display()
            )
        )
    );
    assert_eq!(written, (false, false));
    let (code, _, err) = ran(&top.path, &args, &Environ::new());
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(report.exists() && receipt.exists());
    let bytes = fs::read(&identity).expect("reads");
    let receipt = fs::read_to_string(&receipt).expect("reads");
    assert!(
        receipt.contains(&format!("\"identity.json\": \"{}\"", hexdigest(&bytes))),
        "{receipt}"
    );
}

#[test]
fn the_set_option_selects_the_declaration_every_command_reads() {
    let none = Environ::new();
    assert_eq!(
        ran(&checkout(), &["--set", "aarch64", "options"], &none),
        (
            0,
            "-model\naarch64.cat\n-speedcheck\nfalse\n".to_owned(),
            String::new()
        )
    );
    assert_eq!(
        ran(&checkout(), &["options", "--set=rc11"], &none).1,
        "-model\nrc11.cat\n-speedcheck\nfalse\n"
    );
    for refused in ["x86", "", "RC11", "aarch64.cat"] {
        let (code, out, err) = ran(&checkout(), &["--set", refused, "options"], &none);
        assert_eq!((code, out.as_str()), (2, ""), "{err}");
        assert!(
            err.ends_with(&format!(
                "judge-rc11: error: argument --set: invalid choice: '{refused}' (choose from \
                 'rc11', 'aarch64')\n"
            )),
            "{err}"
        );
    }
    let top = Top::of(&AARCH64, "rc11-command-set");
    top.evidence_for(&|_, text| text);
    let evidence = top.evidence.display().to_string();
    let judge = |set: &[&str]| {
        let revision = "0".repeat(40);
        let mut args = set.to_vec();
        args.extend(["judge", "--evidence", &evidence, "--revision", &revision]);
        ran(&top.path, &args, &none)
    };
    let (code, out, err) = judge(&["--set", "aarch64"]);
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(
        out.starts_with("{\"code\": 0, \"credited\": true, \"reason\": null, \"tests\": {\"K0-clock-writer-fenced\": {"),
        "{out}"
    );
    let receipt = fs::read_to_string(top.evidence.join("receipt.json")).expect("reads");
    assert!(receipt.contains("\"module\": \"aarch64\""), "{receipt}");
    fs::remove_file(top.evidence.join("report.json")).expect("removes");
    fs::remove_file(top.evidence.join("receipt.json")).expect("removes");
    let (code, out, err) = judge(&[]);
    assert_eq!((code, out.as_str()), (2, ""), "{err}");
    assert!(
        err.starts_with("judge-rc11: [Errno 2] No such file or directory: ")
            && err.ends_with("/top/verification/rc11/expected.json'\n"),
        "{err}"
    );
    let derived = ran(
        &top.path,
        &[
            "derive",
            "--set",
            "aarch64",
            "--evidence",
            &evidence,
            "--revision",
            "r",
        ],
        &none,
    );
    assert_eq!((derived.0, derived.2.as_str()), (0, ""));
    assert!(
        derived.1.contains("\"module\": \"aarch64\"")
            && derived.1.contains("\"report\": {\"code\": 0,"),
        "{}",
        derived.1
    );
}

#[test]
fn identity_refuses_options_that_name_another_model_than_the_declared_one_and_writes_no_record() {
    let top = Top::new("rc11-other-model");
    let declared = fs::read_to_string(top.path.join(crate::rc11::EXPECTED)).expect("reads");
    let other = declared.replacen(
        "\"-model\",\n    \"rc11.cat\"",
        "\"-model\",\n    \"sc.cat\"",
        1,
    );
    assert_ne!(other, declared);
    fs::write(top.path.join(crate::rc11::EXPECTED), other).expect("writes");
    let herd = top.evidence.join("herd7");
    crate::fixtures::tests::script(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let (herd, out) = (herd.display().to_string(), top.evidence.join("identity"));
    let evidence = out.display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        "/nonexistent",
        "--evidence",
        &evidence,
    ];
    assert_eq!(
        ran(&top.path, &args, &Environ::new()),
        (
            2,
            String::new(),
            "judge-rc11: the declared options ['-model', 'sc.cat', '-speedcheck', 'false'] are \
             not -model, the declared model 'rc11.cat', -speedcheck and false\n"
                .to_owned()
        )
    );
    assert!(!out.exists(), "the refused identity left a record");
}
