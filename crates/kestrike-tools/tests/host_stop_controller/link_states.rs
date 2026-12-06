//! These cases check the controller's output and exit status for each outcome of the look after a
//! mark's link returns an error: the mark's own entry at the name, an absent name, another file
//! there, and a look that fails.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::rc::Rc;

use kestrike_tools::host_stop_controller::{Fault, Halt};
use kestrike_tools::json::Value;
use kestrike_tools::python::hexdigest;

use super::after_stop::flip;
use super::restoring::{digest, dumps};
use super::sealing::{indented_one, judged, marks_in, parse, window_end};
use super::steps::{Step, late, links};
use super::{COPY, Case, guardrails, listing, set};
use crate::host_stop_support::{START, TARGET, value};

const EIO: &str = "Input/output error";

fn made_then_fails(case: &Case, name: &'static str, code: i32) {
    let mut done = false;
    case.plant(Box::new(move |_, step| {
        (!done && links(step, name)).then(|| {
            done = true;
            late(code)
        })
    }));
}

fn unmade(case: &Case, name: &'static str, code: i32) {
    case.fail_once(code, move |step| links(step, name));
}

fn look_fails(case: &Case, name: &'static str) {
    case.fail_once(
        libc::EACCES,
        move |step| matches!(step, Step::Standing(looked) if *looked == OsStr::new(name)),
    );
}

fn link_error(case: &Case, name: &'static str, made: bool, code: i32) {
    if made {
        made_then_fails(case, name, code);
    } else {
        unmade(case, name, code);
    }
}

fn may_stand(path: &Path, link: &str) -> String {
    format!(
        "{} may stand: the link to its name failed ({link}) and its name cannot be compared with \
         the file this write made (Permission denied), so the link's outcome is not known",
        path.display()
    )
}

fn names(case: &Case) -> Vec<String> {
    case.marks().into_keys().collect()
}

/// A seal whose link creates `collected.json` and then returns `EIO` or `EEXIST` exits 0 with the
/// line of a seal written, and the judge loads the copy. The control arms return the same errors
/// with the name left absent: `EIO` exits 1 as an unwritten seal and `EEXIST` exits 2 with the
/// refusal of a second seal. Another writer's file at the name keeps that refusal and its bytes.
#[test]
fn a_seal_whose_link_returns_an_error_behind_its_own_entry_is_a_seal_written() {
    let sealed = |made: bool, code: i32| {
        let mut case = Case::new("seal-link-error");
        let root = case.restored_copy();
        case.advance_to(window_end().0 + 30.0);
        link_error(&case, "collected.json", made, code);
        let at = case.lengths();
        let exit = case.seal_at(&root);
        let (out, err) = case.since(at);
        (exit, out, err, root, case)
    };
    for code in [libc::EIO, libc::EEXIST] {
        let (exit, out, err, root, _case) = sealed(true, code);
        assert_eq!((exit, err.as_str()), (0, ""), "{code}: {out}");
        let sha = digest(&root.join("injection/collected.json"));
        assert!(
            out.starts_with("host-stop-controller: sealed ")
                && out.ends_with(&format!("; injection/collected.json sha256 {sha}\n")),
            "{code}: {out}"
        );
        judged(&root).expect("the judge loads the sealed copy");
    }
    let (exit, out, err, root, _case) = sealed(false, libc::EIO);
    assert_eq!(
        (exit, out.as_str(), err.as_str()),
        (
            1,
            "",
            "host-stop-controller: collected.json is unwritten: [Errno 5] Input/output error\n"
        )
    );
    assert!(!root.join("injection/collected.json").exists());
    let refused = "host-stop-controller: refused: injection/collected.json exists: the seal is \
                   written once; nothing written\n";
    let (exit, out, err, root, _case) = sealed(false, libc::EEXIST);
    assert_eq!((exit, out.as_str(), err.as_str()), (2, "", refused));
    assert!(!root.join("injection/collected.json").exists());

    let mut case = Case::new("seal-link-other");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    let (mark, mut planted) = (root.join("injection/collected.json"), false);
    let other = mark.clone();
    case.plant(Box::new(move |_, step| {
        if !planted && links(step, "collected.json") {
            planted = true;
            fs::write(&other, b"another writer's seal\n").expect("the other file is made");
        }
        None
    }));
    let at = case.lengths();
    assert_eq!(case.seal_at(&root), 2, "{}", case.output());
    assert_eq!(case.since(at), (String::new(), refused.to_owned()));
    assert_eq!(fs::read(&mark).expect("reads"), b"another writer's seal\n");
}

/// A seal whose look fails after a link error exits 1 whether the link created the entry or left
/// the name absent, for both `EIO` and `EEXIST`. Standard error reports that the mark may stand.
/// Standard output reports the SHA-256 of the last file synced before the link. Both streams
/// describe the mark's status as uncertain.
/// `injection/collected.json` exists exactly when the link created it.
#[test]
fn a_seal_whose_look_fails_behind_a_link_error_may_stand_and_exits_1() {
    for (made, code, link) in [
        (true, libc::EIO, EIO),
        (false, libc::EIO, EIO),
        (true, libc::EEXIST, "File exists"),
        (false, libc::EEXIST, "File exists"),
    ] {
        let row = format!("made {made} errno {code}");
        let mut case = Case::new("seal-may-stand");
        let root = case.restored_copy();
        case.advance_to(window_end().0 + 30.0);
        let passed: Rc<RefCell<Option<String>>> = Rc::default();
        let (seen, mut linked) = (Rc::clone(&passed), false);
        case.plant(Box::new(move |_, step| {
            linked |= links(step, "collected.json");
            if let Step::Fsync(fd) = step
                && !linked
            {
                let bytes = fs::read(format!("/proc/self/fd/{fd}")).expect("the file reads");
                *seen.borrow_mut() = Some(hexdigest(&bytes));
            }
            None
        }));
        link_error(&case, "collected.json", made, code);
        look_fails(&case, "collected.json");
        let at = case.lengths();
        assert_eq!(case.seal_at(&root), 1, "{row}: {}", case.output());
        let (out, err) = case.since(at);
        let mark = root.join("injection/collected.json");
        let sha = passed.borrow().clone().expect("the seal synced its mark");
        assert_eq!(
            err,
            format!("host-stop-controller: {}\n", may_stand(&mark, link)),
            "{row}"
        );
        assert_eq!(
            out,
            format!(
                "host-stop-controller: the mark that may stand: injection/collected.json sha256 \
                 {sha}\n"
            ),
            "{row}"
        );
        for stream in [&out, &err] {
            assert!(
                !stream.contains("linked") && !stream.contains("sealed"),
                "{row}: {stream}"
            );
        }
        assert_eq!(
            marks_in(&root).contains(&"collected.json".to_owned()),
            made,
            "{row}"
        );
        if made {
            assert_eq!(digest(&mark), sha, "{row}");
        }
    }
}

/// When the look confirms that the link created `restoration.json` despite `EIO`, the controller
/// reports success with exit 0 and reports that the target runs again. If the look finds the name
/// absent after `EIO`, the controller exits 1 and reports an unwritten restoration. If the look
/// fails after either link outcome, the controller exits 1 and reports that the mark may stand,
/// and `restoration.json` exists exactly when the link created it.
#[test]
fn a_restoration_whose_link_returns_an_error_is_written_unwritten_or_may_stand() {
    let restored = |made: bool, looked: bool| {
        let mut case = Case::new("restore-link-error");
        assert_eq!(case.run(), 0, "{}", case.output());
        case.start_target(0);
        link_error(&case, "restoration.json", made, libc::EIO);
        if !looked {
            look_fails(&case, "restoration.json");
        }
        let at = case.lengths();
        let exit = case.restore(None);
        let (out, err) = case.since(at);
        let stands = case.marks().contains_key("restoration");
        (exit, out, err, stands, case)
    };
    let (exit, out, err, stands, _case) = restored(true, true);
    assert_eq!((exit, err.as_str(), stands), (0, "", true), "{out}");
    assert!(
        out.ends_with(&format!(
            "host-stop-controller: {TARGET} runs again with both status checks ok\n"
        )),
        "{out}"
    );
    let (exit, out, err, stands, _case) = restored(false, true);
    assert_eq!(
        (exit, err.as_str(), stands),
        (
            1,
            "host-stop-controller: restoration.json is unwritten: [Errno 5] Input/output error\n",
            false
        ),
        "{out}"
    );
    for made in [true, false] {
        let (exit, out, err, stands, case) = restored(made, false);
        let mark = case.evidence.join("injection/restoration.json");
        assert_eq!(
            (exit, err, stands),
            (
                1,
                format!("host-stop-controller: {}\n", may_stand(&mark, EIO)),
                made
            ),
            "made {made}: {out}"
        );
        assert!(!out.contains("runs again"), "made {made}: {out}");
    }
}

fn aborting(label: &str) -> Case {
    let case = Case::new(label);
    case.faulted(flip("gd2-guardrail-5", "ALARM"), false);
    case
}

/// An abort mark whose link creates the entry and then returns `EIO` counts as written: the run's
/// marks include `stopped` beside `abort`, and standard error stays empty. If the look finds the
/// name absent after `EIO`, the run exits 1,
/// reports `abort.json` as unwritten and writes `roles.json` and `stop.json` alone. If the look
/// fails, the run exits 1 as well and reports that `abort.json` may stand. The evidence directory
/// contains `roles.json` and `stop.json` in both cases; it also contains `abort.json` exactly when
/// the link created the entry.
#[test]
fn an_abort_mark_whose_link_returns_an_error_counts_only_where_the_look_finds_it() {
    let mut case = aborting("abort-link-made");
    made_then_fails(&case, "abort.json", libc::EIO);
    let all = ["roles", "stop", "stopped", "abort"];
    case.assert_aborted("guardrail", &all, Some(&guardrails()[4]), None);
    assert_eq!(case.stderr(), "");

    let mut case = aborting("abort-link-unmade");
    unmade(&case, "abort.json", libc::EIO);
    let unwritten = case.run();
    assert_eq!(unwritten, 1, "{}", case.output());
    assert_eq!(
        case.stderr(),
        "host-stop-controller: abort.json is unwritten: OSError: [Errno 5] Input/output error\n"
    );
    assert_eq!(names(&case), ["roles", "stop"]);

    for made in [true, false] {
        let mut case = aborting("abort-may-stand");
        link_error(&case, "abort.json", made, libc::EIO);
        look_fails(&case, "abort.json");
        assert_eq!(case.run(), unwritten, "made {made}: {}", case.output());
        let mark = case.evidence.join("injection/abort.json");
        assert_eq!(
            case.stderr(),
            format!(
                "host-stop-controller: abort.json may stand: Unwritten: {}\n",
                may_stand(&mark, EIO)
            ),
            "made {made}"
        );
        let expected: &[&str] = if made {
            &["abort", "roles", "stop"]
        } else {
            &["roles", "stop"]
        };
        assert_eq!(names(&case), expected, "made {made}");
        let stdout = case.stdout();
        assert!(
            stdout.contains("host-stop-controller: aborted on guardrail ("),
            "made {made}: {stdout}"
        );
    }
}

fn request() -> Value {
    value(&format!(
        r#"{{"identity": "arn:aws:sts::account:assumed-role/gameday-operator/gd2-run",
             "instance": "{TARGET}", "time": {START:?}}}"#
    ))
}

/// A mark's write whose look fails after a link error returns `Fault::MayStand` with the mark's
/// sentence and leaves the list of written marks empty, while the link's entry stands. With the
/// look confirming the entry, `mark` returns `Ok` and records `stop` in `written()`.
#[test]
fn a_mark_that_may_stand_is_its_own_fault_and_stays_off_the_written_marks() {
    let mut case = Case::new("mark-may-stand");
    let evidence = case.evidence.clone();
    made_then_fails(&case, "stop.json", libc::EIO);
    look_fails(&case, "stop.json");
    let written = case.controlled(|controller| {
        controller.set_injection(&evidence);
        match controller.mark("stop", &request()) {
            Err(Halt::Fault(Fault::MayStand(text))) => assert_eq!(
                text.to_string(),
                may_stand(&evidence.join("stop.json"), EIO)
            ),
            other => panic!("{other:?}"),
        }
        controller.written().to_vec()
    });
    assert_eq!(written, Vec::<&str>::new());
    assert_eq!(listing(&case.evidence), [COPY, "stop.json"]);

    let mut case = Case::new("mark-link-made");
    let evidence = case.evidence.clone();
    made_then_fails(&case, "stop.json", libc::EIO);
    let written = case.controlled(|controller| {
        controller.set_injection(&evidence);
        controller
            .mark("stop", &request())
            .expect("the look finds the mark at its name");
        controller.written().to_vec()
    });
    assert_eq!(written, ["stop"]);
    assert_eq!(listing(&case.evidence), [COPY, "stop.json"]);
}

/// A run in which the link of `roles.json`, `stop.json` or `stopped.json` creates its entry and
/// then returns `EIO` exits 0 with all three marks and empty standard error.
#[test]
fn a_run_whose_mark_link_returns_an_error_behind_its_entry_ends_with_exit_0() {
    for name in ["roles.json", "stop.json", "stopped.json"] {
        let mut case = Case::new("run-link-made");
        made_then_fails(&case, name, libc::EIO);
        assert_eq!(case.run(), 0, "{name}: {}", case.output());
        assert_eq!(case.stderr(), "", "{name}");
        assert_eq!(names(&case), ["roles", "stop", "stopped"], "{name}");
    }
}

/// `restore` dates a restoration at or after the stop, and behind a seal it first loads the
/// evidence as the judge does. A sealed copy whose stop and stopped report are dated at 99, before
/// the run window's start at 100, carries matching hashes in its seal. The loader rejects the copy,
/// and `restore` exits 2 before any call and writes no restoration.
#[test]
fn a_restore_behind_a_seal_refuses_a_stop_dated_before_the_run_window() {
    let mut case = Case::new("restore-early-stop");
    assert_eq!(case.run(), 0, "{}", case.output());
    let root = case.copy(&[], &[]);
    case.advance_to(window_end().0 + 30.0);
    assert_eq!(case.seal_at(&root), 0, "{}", case.output());
    let injection = root.join("injection");
    let mut seal = parse(&injection.join("collected.json"));
    for (name, path) in [
        ("stop.json", &["time"][..]),
        ("stopped.json", &["request", "time"][..]),
        ("stopped.json", &["time"][..]),
    ] {
        let mut mark = parse(&injection.join(name));
        set(&mut mark, path, value("99.0"));
        let bytes = indented_one(&mark);
        fs::write(injection.join(name), &bytes).expect("the mark is rewritten");
        let sealed = Value::String(hexdigest(bytes.as_bytes()).as_str().into());
        set(&mut seal, &["files", &format!("injection/{name}")], sealed);
    }
    fs::write(injection.join("collected.json"), dumps(&seal)).expect("the seal is rewritten");
    case.start_target(0);
    let (calls, at) = (case.log().len(), case.lengths());
    assert_eq!(case.restore_at(&root, None), 2, "{}", case.output());
    assert_eq!(
        case.since(at),
        (
            String::new(),
            "host-stop-controller: refused: the baseline window ends after the stop; nothing \
             written\n"
                .to_owned()
        )
    );
    assert_eq!(case.log().len(), calls, "the refusal precedes every call");
    assert!(!injection.join("restoration.json").exists());
}
