//! These cases check the controller's output and exit status for each outcome of the look after a
//! mark's link returns an error: the mark's own entry at the name, an absent name, another file
//! there, and a look that fails.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::rc::Rc;

use kestrike_tools::host_stop::DETAIL_MAX;
use kestrike_tools::host_stop_controller::{Fault, Halt};
use kestrike_tools::json::{Text, Value};
use kestrike_tools::python::hexdigest;

use super::after_stop::flip;
use super::marks::request;
use super::restoring::{digest, dumps};
use super::sealing::{indented_one, judged, marks_in, parse, window_end};
use super::steps::{Step, late, links};
use super::stop_run::names;
use super::{COPY, Case, guardrails, listing, restore_line, set, tail, text_of};
use crate::host_stop_support::{START, TARGET, value};

const EIO: &str = "Input/output error";
const DENIED: &str = "Permission denied";

fn looked_at(step: &Step<'_>, name: &str) -> bool {
    matches!(step, Step::Standing(looked) if *looked == OsStr::new(name))
}

/// Counts the looks at the mark file `name`. A case plants it ahead of a plant that fails the look,
/// since the steps stop at the first plant that returns an error.
fn looks(case: &Case, name: &'static str) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let seen = Rc::clone(&count);
    case.plant(Box::new(move |_, step| {
        if looked_at(step, name) {
            seen.set(seen.get() + 1);
        }
        None
    }));
    count
}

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
    case.fail_once(libc::EACCES, move |step| looked_at(step, name));
}

fn link_error(case: &Case, name: &'static str, made: bool, code: i32) {
    if made {
        made_then_fails(case, name, code);
    } else {
        unmade(case, name, code);
    }
}

fn may_stand(path: &Path, link: &str, look: &str) -> String {
    format!(
        "{} may stand: the link to its name failed ({link}) and its name cannot be compared with \
         the file this write made ({look}), so the link's outcome is not known",
        Text::from_os(path.as_os_str())
    )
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
        let looked = looks(&case, "collected.json");
        link_error(&case, "collected.json", made, code);
        let at = case.lengths();
        let exit = case.seal_at(&root);
        let (out, err) = case.since(at);
        assert_eq!(looked.get(), 1, "made {made} errno {code}");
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

/// The SHA-256 of the last file a case's command synced before the link of `collected.json`,
/// which is the unnamed file of the seal.
fn synced_before_the_link(case: &Case) -> Rc<RefCell<Option<String>>> {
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
    passed
}

fn may_stand_digest(sha: &str) -> String {
    format!(
        "host-stop-controller: the mark that may stand: injection/collected.json sha256 {sha}\n"
    )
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
        let passed = synced_before_the_link(&case);
        link_error(&case, "collected.json", made, code);
        look_fails(&case, "collected.json");
        let at = case.lengths();
        assert_eq!(case.seal_at(&root), 1, "{row}: {}", case.output());
        let (out, err) = case.since(at);
        let mark = root.join("injection/collected.json");
        let sha = passed.borrow().clone().expect("the seal synced its mark");
        assert_eq!(
            err,
            format!("host-stop-controller: {}\n", may_stand(&mark, link, DENIED)),
            "{row}"
        );
        assert_eq!(out, may_stand_digest(&sha), "{row}");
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

/// A seal's link creates `collected.json` and returns `EIO`, and the entry is renamed before the
/// look. The look reads the name as absent, the unnamed file's link count is 1, and the seal exits
/// 1: standard error reports that the mark may stand with both readings, and standard output the
/// SHA-256 of the seal's bytes, which the renamed file holds.
#[test]
fn a_seal_whose_name_reads_absent_beside_a_link_count_of_1_may_stand_and_exits_1() {
    let mut case = Case::new("seal-count");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    let passed = synced_before_the_link(&case);
    made_then_fails(&case, "collected.json", libc::EIO);
    let mark = root.join("injection/collected.json");
    let moved = root.join("moved.json");
    let (from, to) = (mark.clone(), moved.clone());
    case.plant(Box::new(move |_, step| {
        if looked_at(step, "collected.json") {
            fs::rename(&from, &to).expect("the entry is renamed");
        }
        None
    }));
    let at = case.lengths();
    assert_eq!(case.seal_at(&root), 1, "{}", case.output());
    let (out, err) = case.since(at);
    let sha = passed.borrow().clone().expect("the seal synced its mark");
    assert_eq!(
        err,
        format!(
            "host-stop-controller: {} may stand: the link to its name failed ({EIO}) and its name \
             reads as absent while the written file's link count is 1, so the link's outcome is \
             not known\n",
            Text::from_os(mark.as_os_str())
        )
    );
    assert_eq!(out, may_stand_digest(&sha));
    assert!(!mark.exists());
    assert_eq!(digest(&moved), sha);
}

/// When the look confirms that the link created `restoration.json` despite `EIO`, the controller
/// exits 0 and reports that the target runs again. If the look finds the name
/// absent after `EIO`, the controller exits 1 and reports an unwritten restoration. If the look
/// fails after either link outcome, the controller exits 1 and reports that the mark may stand,
/// and `restoration.json` exists exactly when the link created it.
#[test]
fn a_restoration_whose_link_returns_an_error_is_written_unwritten_or_may_stand() {
    let restored = |made: bool, answered: bool| {
        let mut case = Case::new("restore-link-error");
        assert_eq!(case.run(), 0, "{}", case.output());
        case.start_target(0);
        let looked = looks(&case, "restoration.json");
        link_error(&case, "restoration.json", made, libc::EIO);
        if !answered {
            look_fails(&case, "restoration.json");
        }
        let at = case.lengths();
        let exit = case.restore(None);
        let (out, err) = case.since(at);
        let stands = case.marks().contains_key("restoration");
        assert_eq!(looked.get(), 1, "made {made} answered {answered}");
        (exit, out, err, stands, case)
    };
    let (exit, out, err, stands, _case) = restored(true, true);
    assert_eq!((exit, err.as_str(), stands), (0, "", true), "{out}");
    assert!(
        out.ends_with(&format!(
            "host-stop-controller: {TARGET} runs again with both status checks ok; a new run \
             takes a new export of the snapshot, cut after this start\n"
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
                format!("host-stop-controller: {}\n", may_stand(&mark, EIO, DENIED)),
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
    let looked = looks(&case, "abort.json");
    made_then_fails(&case, "abort.json", libc::EIO);
    let all = ["roles", "stop", "stopped", "abort"];
    case.assert_aborted("guardrail", &all, Some(&guardrails()[4]), None);
    assert_eq!(case.stderr(), "");
    assert_eq!(looked.get(), 1);

    let mut case = aborting("abort-link-unmade");
    unmade(&case, "abort.json", libc::EIO);
    let unwritten = case.run();
    assert_eq!(unwritten, 1, "{}", case.output());
    assert_eq!(
        case.stderr(),
        "host-stop-controller: abort.json is unwritten: OSError: [Errno 5] Input/output error\n"
    );
    assert_eq!(names(&case), ["roles", "stop"]);
    let plain = format!("{}\n", restore_line(true, false));
    assert!(case.stdout().ends_with(&plain), "{}", case.stdout());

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
                may_stand(&mark, EIO, DENIED)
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
        assert!(stdout.ends_with(&plain), "made {made}: {stdout}");
    }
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
        match controller.mark("stop", &request(START)) {
            Err(Halt::Fault(Fault::MayStand(text))) => assert_eq!(
                text.to_string(),
                may_stand(&evidence.join("stop.json"), EIO, DENIED)
            ),
            other => panic!("{other:?}"),
        }
        controller.written().to_vec()
    });
    assert_eq!(written, Vec::<&str>::new());
    assert_eq!(listing(&case.evidence), [COPY, "stop.json"]);

    let mut case = Case::new("mark-link-made");
    let evidence = case.evidence.clone();
    let looked = looks(&case, "stop.json");
    made_then_fails(&case, "stop.json", libc::EIO);
    let written = case.controlled(|controller| {
        controller.set_injection(&evidence);
        controller
            .mark("stop", &request(START))
            .expect("the look finds the mark at its name");
        controller.written().to_vec()
    });
    assert_eq!(written, ["stop"]);
    assert_eq!(looked.get(), 1);
    assert_eq!(listing(&case.evidence), [COPY, "stop.json"]);
}

/// A run in which the link of `roles.json`, `stop.json` or `stopped.json` creates its entry and
/// then returns `EIO` exits 0 with all three marks and empty standard error.
#[test]
fn a_run_whose_mark_link_returns_an_error_behind_its_entry_ends_with_exit_0() {
    for name in ["roles.json", "stop.json", "stopped.json"] {
        let mut case = Case::new("run-link-made");
        let looked = looks(&case, name);
        made_then_fails(&case, name, libc::EIO);
        assert_eq!(case.run(), 0, "{name}: {}", case.output());
        assert_eq!(case.stderr(), "", "{name}");
        assert_eq!(names(&case), ["roles", "stop", "stopped"], "{name}");
        assert_eq!(looked.get(), 1, "{name}");
    }
}

/// The controller refuses a run whose `roles.json` may stand, sends no stop request, and exits 2.
/// The refusal carries the mark's sentence. Where the link created `roles.json`, `injection/`
/// keeps it and the refusal says that the directory may stand; where the name stayed absent, the
/// run removes `injection/` and the refusal says so.
#[test]
fn a_run_whose_roles_mark_may_stand_is_refused_and_sends_no_stop() {
    for made in [true, false] {
        let mut case = Case::new("run-roles-may-stand");
        link_error(&case, "roles.json", made, libc::EIO);
        look_fails(&case, "roles.json");
        assert_eq!(case.run(), 2, "made {made}: {}", case.output());
        let injection = case.evidence.join("injection");
        let ending = if made {
            " may stand, since its removal failed or is unsynced (Directory not empty): remove it \
             before another run"
        } else {
            " is removed"
        };
        let spent = super::spent_clause(&case);
        assert_eq!(
            case.stderr(),
            format!(
                "host-stop-controller: refused: Unwritten: {} before roles.json stood; \
                 {}{ending}{spent}\n",
                may_stand(&injection.join("roles.json"), EIO, DENIED),
                injection.display()
            ),
            "made {made}"
        );
        assert_eq!(case.stdout(), "", "made {made}");
        assert!(case.stops().is_empty(), "made {made}");
        let left: &[&str] = if made { &["roles"] } else { &[] };
        assert_eq!(names(&case), left, "made {made}");
    }
}

/// A run whose `stop.json` may stand aborts on `exception` with exit 1 and sends no stop request.
/// Standard error contains the mark's sentence. The abort mark's `detail` begins with
/// `no stop request was sent; Unwritten: ` followed by that sentence. `stop.json` exists exactly
/// when the link created it.
#[test]
fn a_run_whose_stop_mark_may_stand_aborts_and_sends_no_stop() {
    for made in [true, false] {
        let mut case = Case::new("run-stop-may-stand");
        link_error(&case, "stop.json", made, libc::EIO);
        look_fails(&case, "stop.json");
        assert_eq!(case.run(), 1, "made {made}: {}", case.output());
        let sentence = may_stand(&case.evidence.join("injection/stop.json"), EIO, DENIED);
        assert_eq!(
            case.stderr(),
            format!("host-stop-controller: {sentence}\n"),
            "made {made}"
        );
        assert!(case.stops().is_empty(), "made {made}");
        let marks = case.marks();
        let expected: &[&str] = if made {
            &["abort", "roles", "stop"]
        } else {
            &["abort", "roles"]
        };
        assert_eq!(names(&case), expected, "made {made}");
        assert_eq!(
            text_of(&marks["abort"], "cause"),
            "exception",
            "made {made}"
        );
        let detail = text_of(&marks["abort"], "detail");
        assert!(
            detail.starts_with(&format!("no stop request was sent; Unwritten: {sentence}")),
            "made {made}: {detail}"
        );
    }
}

/// The final `stopped.json` may stand, and the run aborts on `exception` with the mark's sentence
/// on standard error. The abort path then writes `stopped.json` itself. Where the first link
/// created the entry, that second link fails on it and standard error names `stopped.json` as a
/// mark that may stand; where the name stayed absent, the second write succeeds. Each run links
/// `stopped.json` twice and ends with exit 1 and the four marks.
#[test]
fn a_final_stopped_mark_that_may_stand_is_named_so_by_the_abort_paths_write() {
    for made in [true, false] {
        let mut case = Case::new("run-stopped-may-stand");
        let linked = Rc::new(Cell::new(0));
        let seen = Rc::clone(&linked);
        case.plant(Box::new(move |_, step| {
            if links(step, "stopped.json") {
                seen.set(seen.get() + 1);
            }
            None
        }));
        link_error(&case, "stopped.json", made, libc::EIO);
        look_fails(&case, "stopped.json");
        assert_eq!(case.run(), 1, "made {made}: {}", case.output());
        let sentence = may_stand(&case.evidence.join("injection/stopped.json"), EIO, DENIED);
        let second = if made {
            "host-stop-controller: stopped.json may stand: FileExistsError: [Errno 17] File exists\n"
        } else {
            ""
        };
        assert_eq!(
            case.stderr(),
            format!("host-stop-controller: {sentence}\n{second}"),
            "made {made}"
        );
        assert_eq!(linked.get(), 2, "made {made}");
        assert_eq!(
            names(&case),
            ["abort", "roles", "stop", "stopped"],
            "made {made}"
        );
        let detail = text_of(&case.marks()["abort"], "detail");
        assert!(
            detail.contains(&format!("Unwritten: {sentence}")),
            "made {made}: {detail}"
        );
    }

    let mut case = Case::new("run-stopped-removed");
    let (mut linked, mut failed) = (0, false);
    case.plant(Box::new(move |_, step| {
        if links(step, "stopped.json") {
            linked += 1;
        }
        (linked == 2 && !failed && matches!(step, Step::Fsync(_))).then(|| {
            failed = true;
            std::io::Error::from_raw_os_error(libc::EIO)
        })
    }));
    unmade(&case, "stopped.json", libc::EIO);
    look_fails(&case, "stopped.json");
    assert_eq!(case.run(), 1, "{}", case.output());
    let mark = case.evidence.join("injection/stopped.json");
    assert_eq!(
        case.stderr(),
        format!(
            "host-stop-controller: {}\nhost-stop-controller: stopped.json is unwritten: \
             Unwritten: {} cannot be synced, so the mark is removed: Input/output error\n",
            may_stand(&mark, EIO, DENIED),
            mark.display()
        )
    );
    assert_eq!(names(&case), ["abort", "roles", "stop"]);
}

#[test]
fn abort_json_stands_at_the_first_stream_write_behind_a_mark_that_may_stand() {
    for name in ["stop.json", "stopped.json"] {
        let mut case = Case::new("run-abort-first");
        let looked = looks(&case, name);
        made_then_fails(&case, name, libc::EIO);
        look_fails(&case, name);
        let held: Rc<RefCell<Option<Vec<String>>>> = Rc::default();
        let (seen, injection) = (Rc::clone(&held), case.evidence.join("injection"));
        case.writes = Some(Rc::new(move |_| {
            if looked.get() >= 1 && seen.borrow().is_none() {
                *seen.borrow_mut() = Some(listing(&injection));
            }
            None
        }));
        assert_eq!(case.run(), 1, "{name}: {}", case.output());
        let first = held.borrow().clone().expect("a stream was written");
        assert!(
            first.contains(&"abort.json".to_owned()),
            "{name}: {first:?}"
        );
    }
}

#[test]
fn a_seal_beside_another_file_whose_link_count_cannot_be_read_may_stand_and_exits_1() {
    let mut case = Case::new("seal-other-uncounted");
    let root = case.restored_copy();
    case.advance_to(window_end().0 + 30.0);
    let passed = synced_before_the_link(&case);
    let (mark, mut planted) = (root.join("injection/collected.json"), false);
    let other = mark.clone();
    case.plant(Box::new(move |_, step| {
        if !planted && links(step, "collected.json") {
            planted = true;
            fs::write(&other, b"another writer's seal\n").expect("the other file is made");
        }
        None
    }));
    case.fail_once(libc::ESTALE, |step| matches!(step, Step::LinkCount));
    let at = case.lengths();
    assert_eq!(case.seal_at(&root), 1, "{}", case.output());
    let (out, err) = case.since(at);
    let sha = passed.borrow().clone().expect("the seal synced its mark");
    assert_eq!(
        err,
        format!(
            "host-stop-controller: {}\n",
            may_stand(&mark, "File exists", "Stale file handle")
        )
    );
    assert_eq!(out, may_stand_digest(&sha));
    assert_eq!(fs::read(&mark).expect("reads"), b"another writer's seal\n");
}

/// An evidence path of about 3,950 bytes puts the words `may stand` past the abort detail's cap of
/// `DETAIL_MAX` characters, so the abort mark's detail ends inside the path, ahead of the steps'
/// digest. Standard error retains the full `stop.json may stand` diagnostic.
#[test]
fn a_long_evidence_path_keeps_the_sentence_of_a_mark_that_may_stand_on_standard_error() {
    let mut case = Case::new("run-long-path");
    let mut evidence = OsString::from(case.evidence.as_os_str());
    let padding = 3_950_usize.saturating_sub(evidence.len());
    evidence.push("/../evidence".repeat(padding / 12));
    made_then_fails(&case, "stop.json", libc::EIO);
    look_fails(&case, "stop.json");
    assert_eq!(case.run_with(evidence.clone()), 1, "{}", case.output());
    let mark = Path::new(&evidence).join("injection/stop.json");
    assert_eq!(
        case.stderr(),
        format!("host-stop-controller: {}\n", may_stand(&mark, EIO, DENIED))
    );
    let detail = text_of(&case.marks()["abort"], "detail");
    assert_eq!(detail.chars().count(), DETAIL_MAX);
    assert!(detail.ends_with(&tail()), "{detail}");
    assert!(!detail.contains("may stand"), "{detail}");
    assert!(case.stops().is_empty());
}

/// The judge and `restore` share the loader's check of the sealed stop: `restore` dates a
/// restoration at or after the stop, and behind a seal it first loads the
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
