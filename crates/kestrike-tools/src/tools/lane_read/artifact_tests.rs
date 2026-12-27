use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::artifact_rows;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::qualified_envelope::UNPROTECTED_REFERENCE;
use crate::tools::json_field::document::Stop;

/// `sha256sum` gives [`ROWS_SHA256`] for the bytes of `ROWS`.
const ROWS: &str = concat!(
    "Archive: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const ROWS_SHA256: &str = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
/// `sha256sum` gives [`REBUILT_SHA256`] for the bytes of `REBUILT`. Only the `libisal.a` digest
/// differs between `REBUILT` and [`ROWS`].
const REBUILT: &str = concat!(
    "Archive: dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const REBUILT_SHA256: &str = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
/// `sha256sum` gives [`ESCAPED_SHA256`] for the bytes of `ESCAPED`, the row of an archive whose
/// name holds a backslash.
const ESCAPED: &str =
    "Archive: \\eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee  lib\\\\n.a\n";
const ESCAPED_SHA256: &str = "b4540d6e6ae7097c6d9eb8190802ddb3730050427cba059a3d03a95315a0e25d";

struct Answered {
    answer: Result<String, Stop>,
    artifact: String,
    rows: String,
}

fn answered(reference: Option<&str>, listed: Option<&[u8]>) -> Answered {
    let measured = listed.map_or_else(|| ROWS_SHA256.to_owned(), hexdigest);
    measured_as(reference, listed, &measured)
}

fn measured_as(reference: Option<&str>, listed: Option<&[u8]>, measured: &str) -> Answered {
    let scratch = Scratch::new("artifact-rows");
    let (artifact, rows) = (scratch.0.join("artifact.json"), scratch.0.join("rows.txt"));
    if let Some(reference) = reference {
        fs::write(&artifact, reference).expect("the reference is written");
    }
    if let Some(listed) = listed {
        fs::write(&rows, listed).expect("the rows are written");
    }
    Answered {
        answer: artifact_rows(artifact.as_os_str(), rows.as_os_str(), measured.as_ref()),
        artifact: artifact.display().to_string(),
        rows: rows.display().to_string(),
    }
}

fn holding(member: &str) -> String {
    format!(r#"{{"archives": "4", "archives_sha256": {member}, "install": "/opt/spdk"}}"#)
}

fn published() -> String {
    holding(&format!("\"{ROWS_SHA256}\""))
}

fn refused(reason: String) -> Result<String, Stop> {
    Err(Stop::exit(1, "").after(format!("{reason}\n")))
}

#[test]
fn a_reference_whose_archives_sha256_is_the_digest_of_the_rows_gives_the_line_of_that_digest() {
    for (rows, digest) in [(ROWS, ROWS_SHA256), (ESCAPED, ESCAPED_SHA256)] {
        let reference = holding(&format!("\"{digest}\""));
        let found = answered(Some(&reference), Some(rows.as_bytes()));
        let line = format!(
            "- artifact reference archives_sha256 {digest}: the SHA-256 of its install's archive \
             rows\n"
        );
        assert_eq!(found.answer, Ok(line));
    }
}

#[test]
fn a_rebuilt_isa_l_row_under_a_reference_that_holds_archives_sha256_is_refused() {
    let found = answered(Some(&published()), Some(REBUILT.as_bytes()));
    let reason = format!(
        "the artifact's archives_sha256 {ROWS_SHA256} differs from {REBUILT_SHA256}, the SHA-256 \
         of the archive rows in {}",
        found.rows
    );
    assert_eq!(found.answer, refused(reason));
}

#[test]
fn a_reference_that_omits_archives_sha256_is_named_unprotected_over_the_measured_rows() {
    let line = "- artifact reference holds no archives_sha256: unprotected, an archive of its \
                install outside native-archives.txt can change under it\n";
    assert_eq!(format!("{UNPROTECTED_REFERENCE}\n"), line);
    for reference in ["{}", r#"{"archives": "4", "install": "/opt/spdk"}"#] {
        for rows in [ROWS, REBUILT] {
            let found = answered(Some(reference), Some(rows.as_bytes()));
            assert_eq!(found.answer, Ok(line.to_owned()), "{reference}: {rows:?}");
        }
        let absent = answered(Some(reference), None);
        let reason = format!(
            "unreadable archive rows {}: {}",
            absent.rows,
            io::Error::from_raw_os_error(libc::ENOENT)
        );
        assert_eq!(absent.answer, refused(reason), "{reference}");
    }
}

#[test]
fn rows_off_the_measured_digest_are_refused_ahead_of_the_read_of_the_reference() {
    let unprotected = r#"{"archives": "4", "install": "/opt/spdk"}"#;
    for reference in [Some(published()), Some(unprotected.to_owned()), None] {
        let found = measured_as(reference.as_deref(), Some(ROWS.as_bytes()), REBUILT_SHA256);
        let reason = format!(
            "the archive rows in {} have the SHA-256 {ROWS_SHA256}, and the run measured \
             {REBUILT_SHA256}",
            found.rows
        );
        assert_eq!(found.answer, refused(reason), "{reference:?}");
    }
    let upper = ROWS_SHA256.to_uppercase();
    for measured in ["", &ROWS_SHA256[1..], upper.as_str()] {
        let found = measured_as(Some(&published()), Some(ROWS.as_bytes()), measured);
        let reason =
            format!("the run measured the archive rows as {measured}, which is no SHA-256 digest");
        assert_eq!(found.answer, refused(reason), "{measured:?}");
    }
}

#[test]
fn an_archives_sha256_off_the_form_of_a_digest_and_an_unread_reference_are_refused() {
    let upper = format!("\"{}\"", ROWS_SHA256.to_uppercase());
    let short = format!("\"{}\"", &ROWS_SHA256[1..]);
    for member in ["null", "7", "\"\"", "[]", &short, &upper] {
        let found = answered(Some(&holding(member)), Some(ROWS.as_bytes()));
        let reason = format!(
            "the artifact reference {} holds an archives_sha256 that is no SHA-256 digest",
            found.artifact
        );
        assert_eq!(found.answer, refused(reason), "{member}");
    }
    let absent = answered(None, Some(ROWS.as_bytes()));
    let reason = format!(
        "unreadable artifact reference {}: {}",
        absent.artifact,
        io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(absent.answer, refused(reason));
    let listed = answered(Some("[]"), Some(ROWS.as_bytes()));
    let reason = format!(
        "the artifact reference {} holds list, where a record is required",
        listed.artifact
    );
    assert_eq!(listed.answer, refused(reason));
    let cut = answered(Some(&published()[..40]), Some(ROWS.as_bytes()));
    let opening = format!("unreadable artifact reference {}: ", cut.artifact);
    let Err(stop) = cut.answer else {
        panic!("a reference cut short is refused");
    };
    assert!(stop.stdout.starts_with(&opening), "{}", stop.stdout);
    assert_eq!((stop.code, stop.stderr.as_str()), (1, ""));
}

/// `sha256sum` gives [`REVERSED_SHA256`] for the rows of [`ROWS`] in reverse order.
const REVERSED_SHA256: &str = "a1ebad084e62891ddbd05fb8daa12abcab6fd92ed478fbbb67556e88605e4ba7";

#[test]
fn the_digest_follows_the_recorded_order_of_the_rows() {
    let reversed: String = ROWS.lines().rev().map(|row| format!("{row}\n")).collect();
    let sorted = answered(Some(&published()), Some(reversed.as_bytes()));
    let reason = format!(
        "the artifact's archives_sha256 {ROWS_SHA256} differs from {REVERSED_SHA256}, the SHA-256 \
         of the archive rows in {}",
        sorted.rows
    );
    assert_eq!(sorted.answer, refused(reason));
    let reference = holding(&format!("\"{REVERSED_SHA256}\""));
    let recorded = answered(Some(&reference), Some(reversed.as_bytes()));
    let line = format!(
        "- artifact reference archives_sha256 {REVERSED_SHA256}: the SHA-256 of its install's \
         archive rows\n"
    );
    assert_eq!(recorded.answer, Ok(line));
}

/// `artifact_rows` requires a regular file for each operand.
#[test]
fn an_operand_that_is_a_fifo_or_a_directory_is_refused_with_no_wait() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("artifact-kinds");
    let (reference, rows) = (scratch.0.join("artifact.json"), scratch.0.join("rows.txt"));
    fs::write(&reference, published()).expect("the reference is written");
    fs::write(&rows, ROWS).expect("the rows are written");
    let fifo = scratch.0.join("fifo");
    let named = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    let measured = std::ffi::OsStr::new(ROWS_SHA256);
    for odd in [fifo.as_path(), scratch.0.as_path()] {
        let reason =
            |what: &str| format!("unreadable {what} {}: it is no regular file", odd.display());
        assert_eq!(
            artifact_rows(reference.as_os_str(), odd.as_os_str(), measured),
            refused(reason("archive rows"))
        );
        assert_eq!(
            artifact_rows(odd.as_os_str(), rows.as_os_str(), measured),
            refused(reason("artifact reference"))
        );
    }
}

#[test]
fn archive_rows_off_the_form_of_a_row_are_refused() {
    let row = |digest: &str, name: &str| format!("Archive: {digest}  {name}\n");
    let (sum, upper) = ("a".repeat(64), "A".repeat(64));
    let no_row = "line 1 of <rows> is no Archive row";
    let cases: [(String, &str); 9] = [
        (String::new(), "<rows> holds no Archive row"),
        (
            ROWS.trim_end().to_owned(),
            "<rows> ends in a line without its line feed",
        ),
        (format!("{sum}  libspdk_nvme.a\n"), no_row),
        (format!("{ROWS}\n"), "line 4 of <rows> is no Archive row"),
        (row(&upper, "libisal.a"), no_row),
        (row(&sum[1..], "libisal.a"), no_row),
        (row(&sum, ""), no_row),
        (ROWS.replace('\n', "\r\n"), no_row),
        (
            format!("{ROWS}{}", row(&sum, "librte_eal.a")),
            "line 4 of <rows> names an archive that an earlier row names",
        ),
    ];
    for (rows, reason) in cases {
        let found = answered(Some(&published()), Some(rows.as_bytes()));
        let reason = reason.replace("<rows>", &found.rows);
        assert_eq!(found.answer, refused(reason), "{rows:?}");
    }
    let absent = answered(Some(&published()), None);
    let reason = format!(
        "unreadable archive rows {}: {}",
        absent.rows,
        io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(absent.answer, refused(reason));
}

const LABELS: [&str; 5] = [
    "the guest inputs file",
    "the artifact reference",
    "the guest kernel",
    "the guest initrd",
    "the guest emulator",
];

struct Places {
    scratch: Scratch,
    evidence: PathBuf,
    outside: [PathBuf; 5],
}

impl Places {
    fn new() -> Self {
        let scratch = Scratch::new("provisioned-apart");
        let (evidence, provisioned) = (scratch.0.join("evidence"), scratch.0.join("provisioned"));
        for directory in [&evidence, &provisioned, &evidence.join("guest")] {
            fs::create_dir(directory).expect("the directory is made");
        }
        let outside = [
            "inputs.env",
            "artifact.json",
            "bzImage",
            "initrd.img",
            "qemu",
        ]
        .map(|name| provisioned.join(name));
        let inside = [evidence.join("build.txt"), evidence.join("guest/kernel")];
        for file in outside.iter().chain(&inside) {
            fs::write(file, "provisioned\n").expect("the file is written");
        }
        Self {
            scratch,
            evidence,
            outside,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.scratch.0.join(name)
    }

    fn link(&self, name: &str, target: &str) -> PathBuf {
        let link = self.at(name);
        std::os::unix::fs::symlink(target, &link).expect("the link is made");
        link
    }

    fn apart(&self, at: usize, file: &Path) -> Result<String, Stop> {
        let mut inputs = self.outside.clone().map(PathBuf::into_os_string);
        inputs[at] = file.as_os_str().to_owned();
        super::provisioned_apart(self.evidence.as_os_str(), inputs.each_ref())
    }

    fn through(&self, at: usize, file: &Path) -> Result<String, Stop> {
        refused(format!(
            "{} {} resolves through the evidence directory {}, where the lane writes and removes \
             files; provision it outside that directory",
            LABELS[at],
            file.display(),
            self.evidence.display()
        ))
    }
}

#[test]
fn each_input_named_in_the_evidence_directory_is_refused_under_its_own_label() {
    let places = Places::new();
    places.link("linked", "evidence");
    for at in 0..LABELS.len() {
        for spelled in [
            "evidence/build.txt",
            "evidence/./build.txt",
            "linked/build.txt",
            "provisioned/../evidence/build.txt",
            "evidence/guest/kernel",
            "evidence/guest/../../provisioned/bzImage",
            "evidence/absent.img",
        ] {
            let file = places.at(spelled);
            assert_eq!(
                places.apart(at, &file),
                places.through(at, &file),
                "{at}: {spelled}"
            );
        }
    }
    let mut inputs = places.outside.clone().map(PathBuf::into_os_string);
    let (first, second) = (places.at("evidence/build.txt"), places.at("evidence/guest"));
    (inputs[1], inputs[3]) = (first.clone().into(), second.into());
    assert_eq!(
        super::provisioned_apart(places.evidence.as_os_str(), inputs.each_ref()),
        places.through(1, &first)
    );
}

#[test]
fn a_link_in_the_evidence_directory_on_the_way_to_a_file_outside_it_is_refused() {
    let places = Places::new();
    fs::create_dir(places.at("store")).expect("the store is made");
    fs::write(places.at("store/kernel"), "provisioned\n").expect("the kernel is written");
    places.link("evidence/run.txt", "../store");
    places.link("evidence/hop", "../store/kernel");
    let evidence = fs::canonicalize(&places.evidence).expect("the evidence directory resolves");
    for file in [
        places.at("evidence/run.txt/kernel"),
        places
            .link("provisioned/via", "../evidence/run.txt")
            .join("kernel"),
        places.link("provisioned/chained.img", "../evidence/hop"),
        places.link("provisioned/direct.img", "../evidence/build.txt"),
    ] {
        let resolved = fs::canonicalize(&file).expect("the file resolves");
        assert_eq!(
            (resolved.starts_with(&evidence), places.apart(2, &file)),
            (file.ends_with("direct.img"), places.through(2, &file)),
            "{}",
            file.display()
        );
    }
}

#[test]
fn an_input_whose_lookup_stays_outside_the_evidence_directory_gives_an_empty_answer() {
    let places = Places::new();
    let kernel = &places.outside[2];
    assert_eq!(places.apart(2, kernel), Ok(String::new()));
    fs::hard_link(kernel, places.at("evidence/exit.txt")).expect("the second name is made");
    places.link("provisioned/kernel.link", "bzImage");
    for spelled in [
        "provisioned/bzImage",
        "evidence/../provisioned/bzImage",
        "provisioned/kernel.link",
        "provisioned/absent.img",
        "provisioned/absent/bzImage",
        "provisioned/bzImage/below",
        "",
    ] {
        let file = match spelled {
            "" => PathBuf::new(),
            spelled => places.at(spelled),
        };
        assert_eq!(places.apart(2, &file), Ok(String::new()), "{spelled:?}");
    }
}

#[test]
fn a_relative_input_is_looked_up_from_the_working_directory() {
    let places = Places::new();
    let answer = |directory: &str, file: &str| {
        let (places, directory) = (&places, places.at(directory));
        std::thread::scope(|scope| {
            let entered = scope.spawn(move || {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; once it returns 0,
                // `set_current_dir` changes the working directory of this thread alone.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(&directory).expect("the thread enters the directory");
                places.apart(2, Path::new(file))
            });
            entered.join().expect("the thread ends")
        })
    };
    for (directory, file, inside) in [
        ("evidence/guest", "kernel", true),
        ("provisioned", "../evidence/build.txt", true),
        ("provisioned", "bzImage", false),
    ] {
        let expected = match inside {
            true => places.through(2, Path::new(file)),
            false => Ok(String::new()),
        };
        assert_eq!(answer(directory, file), expected, "{directory}: {file}");
    }
}

#[test]
fn an_input_under_a_bind_mount_of_the_evidence_directory_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    const CASE: &str = "tools::lane_read::artifact::tests::\
                        an_input_under_a_bind_mount_of_the_evidence_directory_is_refused";
    const PARENT_NS: &str = "KESTRIKE_TEST_PROVISIONED_APART_PARENT_NS";
    const PRIVATE: [&str; 3] = ["mount", "--make-rprivate", "/"];
    const DONE: &str = "the inputs under the bind mount were refused";
    const SKIP: &str = "skipped: a bind mount in a private mount namespace is unavailable";
    let isolated = || {
        let mut command = Command::new("timeout");
        command.args(["15s", "unshare", "-Urm", "--"]);
        command
    };
    let here = fs::read_link("/proc/self/ns/mnt").expect("the mount namespace has a link");
    let Some(parent) = std::env::var_os(PARENT_NS) else {
        let probe = isolated()
            .args(PRIVATE)
            .output()
            .expect("the namespace probe starts");
        if !probe.status.success() {
            assert_ne!(probe.status.code(), Some(124), "the probe timed out");
            let said = String::from_utf8_lossy(&probe.stderr);
            eprintln!("{SKIP}: {}; the case's body did not run", said.trim());
            return;
        }
        let run = isolated()
            .arg(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", CASE, "--nocapture"])
            .env(PARENT_NS, &here)
            .output()
            .expect("the isolated case starts");
        let (output, errors) = (
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr),
        );
        assert!(
            run.status.success() && output.contains("1 passed"),
            "{output}\n{errors}"
        );
        match errors.lines().find(|line| line.starts_with(SKIP)) {
            Some(skip) => eprintln!("{skip}"),
            None => assert!(output.contains(DONE), "{output}\n{errors}"),
        }
        return;
    };
    assert_ne!(
        here.as_os_str(),
        parent,
        "the case runs in a private mount namespace"
    );
    let private = Command::new(PRIVATE[0]).args(&PRIVATE[1..]).status();
    assert!(private.expect("mount starts").success());
    let places = Places::new();
    let view = places.at("view");
    fs::create_dir(&view).expect("the mount point is made");
    let name = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
    let (from, to) = (name(&places.evidence), name(&view));
    // SAFETY: both NUL-terminated names live through `mount`, which reads a bind mount's source
    // and target alone.
    let mounted = unsafe {
        libc::mount(
            from.as_ptr(),
            to.as_ptr(),
            std::ptr::null(),
            libc::MS_BIND,
            std::ptr::null(),
        )
    };
    if mounted != 0 {
        let error = io::Error::last_os_error();
        let denied = [libc::EPERM, libc::EACCES, libc::ENODEV].map(Some);
        assert!(denied.contains(&error.raw_os_error()), "mount: {error}");
        eprintln!("{SKIP}: {error}; the case's body did not run");
        return;
    }
    let evidence = fs::canonicalize(&places.evidence).expect("the evidence directory resolves");
    for (at, spelled) in [(2, "view/build.txt"), (4, "view/guest/kernel")] {
        let file = places.at(spelled);
        let resolved = fs::canonicalize(&file).expect("the file resolves");
        assert!(!resolved.starts_with(&evidence), "{}", resolved.display());
        assert_eq!(
            places.apart(at, &file),
            places.through(at, &file),
            "{spelled}"
        );
    }
    assert_eq!(places.apart(2, &places.outside[2]), Ok(String::new()));
    // SAFETY: the NUL-terminated name lives through `umount2`.
    assert_eq!(unsafe { libc::umount2(to.as_ptr(), libc::MNT_DETACH) }, 0);
    println!("{DONE}");
}

#[test]
fn a_walk_of_more_than_forty_links_and_an_unread_evidence_directory_give_no_answer() {
    let places = Places::new();
    let unresolved = |answer: Result<String, Stop>| {
        let Err(stop) = answer else {
            panic!("an unresolved walk gives no answer");
        };
        assert_eq!((stop.stdout.as_str(), stop.named), ("", true), "{stop:?}");
        (stop.code, stop.stderr)
    };
    let looped = io::Error::from_raw_os_error(libc::ELOOP);
    let first = places.link("provisioned/first", "second");
    places.link("provisioned/second", "first");
    assert_eq!(
        unresolved(places.apart(2, &first)),
        (3, format!("{}: {looped}", first.display()))
    );
    places.link("provisioned/link-0", "bzImage");
    for at in 1..=40 {
        let link = format!("provisioned/link-{at}");
        places.link(&link, &format!("link-{}", at - 1));
    }
    let (forty, more) = (
        places.at("provisioned/link-39"),
        places.at("provisioned/link-40"),
    );
    assert_eq!(places.apart(2, &forty), Ok(String::new()));
    assert_eq!(
        unresolved(places.apart(2, &more)),
        (3, format!("{}: {looped}", more.display()))
    );
    let absent = places.at("absent");
    let inputs = places.outside.clone().map(PathBuf::into_os_string);
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    assert_eq!(
        unresolved(super::provisioned_apart(
            absent.as_os_str(),
            inputs.each_ref()
        )),
        (3, format!("{}: {missing}", absent.display()))
    );
}

#[test]
fn measured_rows_gives_the_line_of_the_measured_digest_or_the_refusal_of_the_rows() {
    let scratch = Scratch::new("measured-rows");
    let rows = scratch.0.join("rows.txt");
    let measured = |listed: Option<&str>, digest: &str| {
        if rows.exists() {
            fs::remove_file(&rows).expect("the earlier rows are removed");
        }
        if let Some(listed) = listed {
            fs::write(&rows, listed).expect("the rows are written");
        }
        super::measured_rows(rows.as_os_str(), digest.as_ref())
    };
    assert_eq!(
        measured(Some(ROWS), ROWS_SHA256),
        Ok(format!(
            "- measured archives_sha256 {ROWS_SHA256}: the SHA-256 of the install's archive rows\n"
        ))
    );
    let shown = rows.display();
    assert_eq!(
        measured(Some(REBUILT), ROWS_SHA256),
        refused(format!(
            "the archive rows in {shown} have the SHA-256 {REBUILT_SHA256}, and the run measured \
             {ROWS_SHA256}"
        ))
    );
    let upper = ROWS_SHA256.to_uppercase();
    for digest in ["", &ROWS_SHA256[1..], upper.as_str()] {
        assert_eq!(
            measured(Some(ROWS), digest),
            refused(format!(
                "the run measured the archive rows as {digest}, which is no SHA-256 digest"
            )),
            "{digest:?}"
        );
    }
    let no_row = "no row\n";
    assert_eq!(
        measured(Some(no_row), &hexdigest(no_row.as_bytes())),
        refused(format!("line 1 of {shown} is no Archive row"))
    );
    assert_eq!(
        measured(None, ROWS_SHA256),
        refused(format!(
            "unreadable archive rows {shown}: {}",
            io::Error::from_raw_os_error(libc::ENOENT)
        ))
    );
}
