//! `run` holds one stated GD-2 run record to the seal `--seal` names and to a rerun of the
//! game-day judge over the evidence directory and prints `{refused, doubt, image}` as one JSON line,
//! returning 0; a non-null `refused` or `doubt` is the confirmation's verdict on the record. A
//! `Refusal` from `admitted` is one line on standard error, returning 1 where that line is written,
//! with standard output left empty. The line of a `Refusal` that carries the mark of a failed
//! reservation is the fixed text `readiness-admission: not enough memory`. The read of the stated
//! record's bytes carries no such mark: where it finds no room, its line names the record.

pub const NAME: &str = "readiness-admission";

#[cfg(target_os = "linux")]
const USAGE: &str =
    "usage: readiness-admission [-h] --evidence EVIDENCE --record RECORD --seal SEAL";

#[cfg(target_os = "linux")]
const DESCRIPTION: &str =
    "Admit one stated GD-2 run record on its pinned seal and the game-day judge's rerun.

optional arguments:
  -h, --help           show this help message and exit
  --evidence EVIDENCE  the evidence directory the game-day judge reruns over
  --record RECORD      the stated run record
  --seal SEAL          the seal_sha256 the record is held to
";

#[cfg(target_os = "linux")]
const OPTIONS: [crate::args::Opt; 4] = {
    use crate::args::{Kind, Opt, any};
    const fn value(names: &'static [&'static str]) -> Opt {
        Opt {
            names,
            kind: Kind::Value {
                required: true,
                check: any,
            },
        }
    }
    [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        value(&["--evidence"]),
        value(&["--record"]),
        value(&["--seal"]),
    ]
};

#[cfg(target_os = "linux")]
const STREAM_FAILED: u8 = 120;

/// `run` returns 0 behind help or the printed line, the reader's code behind a usage text, 1 behind a
/// `Refusal` and 120 where a write to a standard stream fails, `EBADF` on a descriptor open for
/// reading among them.
#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io;
    use std::os::fd::AsFd;

    use crate::args::{Parsed, Prefixes, Reader};
    use crate::stream::{catch_file_size_signal, emit};

    let (stdout, stderr) = (io::stdout(), io::stderr());
    let (out, err) = (stdout.as_fd(), stderr.as_fd());
    let failed = |line: &str, code| emit(err, line).map_or(STREAM_FAILED, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return failed(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = format!("{USAGE}\n\n{DESCRIPTION}");
    let reader = Reader::new(NAME, USAGE, &help, Prefixes::Select, &OPTIONS);
    let printed = match reader.parse(args) {
        Parsed::Run(values) => {
            let value = |name| values.get(name).expect("each option is required");
            match admitted(top, value("--evidence"), value("--record"), value("--seal")) {
                Ok(line) => line,
                Err(refusal) => return failed(&line(&refusal), 1),
            }
        }
        Parsed::Help(help) => help,
        Parsed::Refused { code, text } => return failed(&text, code),
    };
    let Err(error) = emit(out, &printed) else {
        return 0;
    };
    let _ = emit(err, &format!("{NAME}: standard output: {error}\n"));
    STREAM_FAILED
}

/// The line of `refusal` on standard error: the tool's name, `: ` and the sentence. For the fault of
/// a failed reservation ([`crate::hit_gate::Refusal::unfit`]), which holds no sentence, the line is
/// fixed text, so `line` asks nothing of the allocator that has just refused.
#[cfg(target_os = "linux")]
fn line(refusal: &crate::hit_gate::Refusal) -> std::borrow::Cow<'static, str> {
    if refusal.is_unfit() {
        std::borrow::Cow::Borrowed("readiness-admission: not enough memory\n")
    } else {
        std::borrow::Cow::Owned(format!("{NAME}: {refusal}\n"))
    }
}

/// `admitted` reads the pinned game-day catalog and fault-injection profiles under `top`, then the
/// stated record at `record`, reruns the game-day judge over `evidence` through the launcher with
/// `<top>/target` as the rerun's target, and returns the printed line of the confirmation under
/// `seal`. `ev` holds the stated record one level and the rerun's record two levels below its top.
#[cfg(target_os = "linux")]
fn admitted(
    top: &std::path::Path,
    evidence: &std::ffi::OsStr,
    record: &std::ffi::OsStr,
    seal: &std::ffi::OsStr,
) -> Result<String, crate::hit_gate::Refusal> {
    use std::ffi::OsString;

    use crate::hit_gate::{Form, Refusal, read_file};
    use crate::json::{Object, Value};
    use crate::readiness::{PINS, confirmation, rerun};
    use crate::recovery_packages::parse;
    use crate::text::{Text, text};

    let pinned = |key: &str, what: &str| {
        let (_, path, _) = PINS
            .iter()
            .find(|pin| pin.0 == key)
            .expect("PINS holds key");
        let what = Text::from(what);
        parse(&read_file(&top.join(path), Form::Path, &what, None)?, &what)
    };
    let catalog = pinned("gamedays_sha256", "the game-day catalog")?;
    let profiles = pinned("fis_profiles_sha256", "the fault-injection profiles")?;
    let what = Text::from("the stated record");
    let stated = parse(
        &std::fs::read(record).map_err(|error| {
            let path = Text::from_os(record).repr();
            let reason = crate::plants::files::strerror(&error);
            Refusal::refused(text!(what.clone(), " ", path, " is unreadable: ", reason))
        })?,
        &what,
    )?;
    let [shell, launcher] = crate::hook::LAUNCHER;
    let command = [OsString::from(shell), top.join(launcher).into_os_string()];
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    let evidence = Text::from_os(evidence);
    let target = top.join("target");
    let again = rerun(
        &command,
        &target,
        Some(&evidence),
        &catalog,
        &profiles,
        &environ,
    )?;
    let image = match &again {
        Value::Object(members) => members.get("image_sha256").cloned(),
        _ => None,
    }
    .unwrap_or(Value::Null);
    let mut input = Object::new();
    input.insert("seal_sha256", Value::String(Text::from_os(seal)));
    let mut ev = Object::new();
    ev.insert("record", stated);
    ev.insert("input", Value::Object(input));
    ev.insert("rerun", again);
    let (refused, doubt) = confirmation(&Value::Object(ev), &Value::Null)?;
    let mut printed = Object::new();
    printed.insert("refused", refused.map_or(Value::Null, Value::Object));
    printed.insert("doubt", doubt.map_or(Value::Null, Value::String));
    printed.insert("image", image);
    Ok(crate::json::line(&Value::Object(printed)) + "\n")
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"readiness-admission: error: the tool needs Linux\n");
    2
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::ffi::OsString;
    use std::fs::File;
    use std::io::{self, Write as _};
    use std::os::fd::{AsFd, AsRawFd};
    use std::path::Path;

    use super::{line, run};
    use crate::gameday::{CATALOG, PROFILES};
    use crate::heap::{asked, limited, refusals};
    use crate::hit_gate::Refusal;
    use crate::hit_gate::test_support::{UNFIT_LIMIT, file, sparse, top};
    use crate::paths::tests::{Scratch, names_in};
    use crate::text::Text;

    const IMAGE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const SEAL: &str = "5ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea15ea1";

    /// A HELD run record under `SEAL`: the stated record, and the small record of the rerun.
    fn held() -> String {
        format!(
            r#"{{"schema": 1, "run_status": "COMPLETED", "verdict": "HELD", "seal": {{"sha256": "{SEAL}", "algorithm": "sha256"}}}}"#
        )
    }

    /// `planted` fills `at` as a top that `run` reads: the checkout's pinned game-day catalog and
    /// fault-injection profiles, an `evidence` directory, the stated record `stated.json`, and as
    /// `scripts/tool.sh` a stand-in that prints an image line, moves `scripts/tool.sh.record` to
    /// the path of `--record=` and exits 0.
    fn planted(at: &Path) {
        for directory in [
            "verification",
            "verification/readiness",
            "scripts",
            "evidence",
        ] {
            std::fs::create_dir(at.join(directory)).expect("a directory is made");
        }
        for document in [CATALOG, PROFILES] {
            let bytes = std::fs::read(top().join(document)).expect("a pinned document reads");
            file(&at.join(document), &bytes);
        }
        let stand_in = format!(
            "for arg do\n  case $arg in --record=*) record=${{arg#--record=}} ;; esac\ndone\n\
             printf 'sha256 {IMAGE}\\n'\nmv -- \"$0.record\" \"$record\"\nexit 0\n"
        );
        file(&at.join("scripts/tool.sh"), stand_in.as_bytes());
        file(&at.join("stated.json"), held().as_bytes());
    }

    /// `apart` runs `work` with the new files `<name>.out` and `<name>.err` of `at` on the standard
    /// descriptors 1 and 2, puts the descriptors' own files back, and returns the result of `work`
    /// with what each file holds, so the bytes `work` writes stand apart from the harness's. It
    /// flushes Rust's standard output ahead of the replacement and behind `work`, so a line that
    /// waits in that buffer lands on the side it was written on.
    fn apart<T>(at: &Path, name: &str, work: impl FnOnce() -> T) -> (T, String, String) {
        let flushed = || io::stdout().flush().expect("standard output is flushed");
        let moved = |from: i32, number: i32| {
            // SAFETY: `dup2` takes two descriptor numbers by value and touches no memory. `from`
            // is open, and the case runs alone in its process, so nothing else uses `number`.
            let placed = unsafe { libc::dup2(from, number) };
            assert_eq!(placed, number, "dup2: {}", io::Error::last_os_error());
        };
        let own = [io::stdout().as_fd(), io::stderr().as_fd()]
            .map(|stream| stream.try_clone_to_owned().expect("a stream is duplicated"));
        let paths = ["out", "err"].map(|stream| at.join(format!("{name}.{stream}")));
        flushed();
        for (path, number) in paths.iter().zip([1, 2]) {
            let made = File::create_new(path).expect("an output file is made");
            moved(made.as_raw_fd(), number);
        }
        let result = work();
        flushed();
        for (kept, number) in own.iter().zip([1, 2]) {
            moved(kept.as_raw_fd(), number);
        }
        let [out, err] =
            paths.map(|path| std::fs::read_to_string(path).expect("an output file reads"));
        (result, out, err)
    }

    /// Where the record of the rerun's judge finds no room, `run` writes its fixed line on
    /// standard error and nothing on standard output and returns 1, behind exactly one refused
    /// request, and leaves `<top>/target` empty. The judge exits 0 with an image line and a record
    /// one byte longer than the limit on the case's thread. Under the same limit, with the same
    /// pins, stated record and seal, a judge that writes the stated record again gives the printed
    /// line with no refusal, no doubt and the image, an empty standard error and 0. A `run` that
    /// reads the fault as a judge's failure prints the doubt and returns 0.
    ///
    /// The case runs in a test executable of its own, which holds the limiting allocator: it puts
    /// files on the two standard descriptors and `run` installs a signal handler, so the role
    /// claims its start as a case that runs alone. That executable's libtest captures nothing, so
    /// the two files also hold what a print macro writes.
    #[test]
    fn a_rerun_s_record_that_finds_no_room_is_the_fixed_line_on_standard_error_and_exit_1() {
        const NAME: &str =
            "a_rerun_s_record_that_finds_no_room_is_the_fixed_line_on_standard_error_and_exit_1";
        const ROLE: &str = "KESTRIKE_TOOLS_READINESS_ADMISSION_NO_ROOM";
        let test = crate::restart::case_id(module_path!(), NAME);
        if crate::restart::started_alone(ROLE, &test).is_none() {
            let own = std::env::current_exe().expect("the test executable is named");
            let mut child = std::process::Command::new(own);
            child.env("RUST_TEST_NOCAPTURE", "1");
            crate::restart::rerun(child, module_path!(), NAME, ROLE);
            return;
        }
        let scratch = Scratch::new("readiness-admission");
        let top = scratch.0.join("top");
        std::fs::create_dir(&top).expect("the top is made");
        planted(&top);
        let record = top.join("scripts/tool.sh.record");
        let args = [
            OsString::from("--evidence"),
            top.join("evidence").into_os_string(),
            OsString::from("--record"),
            top.join("stated.json").into_os_string(),
            OsString::from("--seal"),
            OsString::from(SEAL),
        ];
        let admitted = |name: &str| {
            apart(&scratch.0, name, || {
                limited(UNFIT_LIMIT, || refusals(|| run(&top, &args)))
            })
        };
        file(&record, held().as_bytes());
        let ((code, refused), out, err) = admitted("fitting");
        let printed = format!("{{\"refused\": null, \"doubt\": null, \"image\": \"{IMAGE}\"}}\n");
        assert_eq!(
            (code, out.as_str(), err.as_str(), refused),
            (0, printed.as_str(), "", 0),
            "the small record"
        );
        file(&record, b"");
        let made = File::options()
            .write(true)
            .open(&record)
            .expect("the record opens");
        sparse(
            &made,
            u64::try_from(UNFIT_LIMIT + 1).expect("a length fits a u64"),
        );
        // The writer closes ahead of the run: the stand-in moves the file into the rerun's scratch
        // directory, which the rerun removes.
        drop(made);
        let ((code, refused), out, err) = admitted("no-room");
        assert_eq!(
            (code, out.as_str(), err.as_str(), refused),
            (1, "", "readiness-admission: not enough memory\n", 1),
            "the record that finds no room"
        );
        assert_eq!(names_in(&top.join("target")), Vec::<String>::new());
    }

    /// Under a limit that refuses every request of the allocator, the line of a failed reservation
    /// is the tool's fixed text and asks for no byte; a refusal that holds a sentence is the tool's
    /// name, `: ` and that sentence.
    #[test]
    fn the_line_of_a_failed_reservation_is_fixed_text_that_asks_nothing_of_the_allocator() {
        let mark = Refusal::unfit();
        let (said, bytes) = limited(0, || asked(|| line(&mark)));
        assert_eq!(said, "readiness-admission: not enough memory\n");
        assert_eq!(bytes, 0, "bytes asked");
        let worded = Refusal::refused(Text::from("the stated record 'r' is unreadable"));
        assert_eq!(
            line(&worded),
            "readiness-admission: the stated record 'r' is unreadable\n"
        );
    }
}
