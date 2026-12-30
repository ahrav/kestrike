//! `run` holds one stated GD-2 run record to the seal `--seal` names and to a rerun of the
//! game-day judge over the evidence directory and prints `{refused, doubt, image}` as one JSON line,
//! returning 0; a non-null `refused` or `doubt` is the confirmation's verdict on the record. A
//! `Refusal` from `admitted` is one line on standard error, returning 1 where that line is written,
//! with standard output left empty. The line of a `Refusal::unfit`, which a reservation that fails
//! during a read or a parse returns, is the fixed text `readiness-admission: not enough memory`.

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
                Err(refusal) => return failed(&refused(&refusal), 1),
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

/// `refused` is the line `run` writes for a refusal of `admitted`. The line of a
/// [`Refusal::unfit`](crate::hit_gate::Refusal::unfit) is fixed text, for which `refused` asks
/// nothing of the allocator; every other line is formatted.
#[cfg(target_os = "linux")]
fn refused(refusal: &crate::hit_gate::Refusal) -> std::borrow::Cow<'static, str> {
    if refusal.is_unfit() {
        "readiness-admission: not enough memory\n".into()
    } else {
        format!("{NAME}: {refusal}\n").into()
    }
}

/// `admitted` reads the pinned game-day catalog and fault-injection profiles under `top`, then the
/// stated record at `record`, reruns the game-day judge over `evidence` through the launcher with
/// `<top>/target` as the rerun's target, and returns the printed line of the confirmation under
/// `seal`. `ev` holds the stated record one level and the rerun's record two levels below its top.
///
/// # Errors
///
/// Each refusal of the reads, the parses, the rerun and the confirmation. A read of the stated record
/// whose bytes find no room returns `Refusal::unfit`, as the reads of the pinned files do.
#[cfg(target_os = "linux")]
fn admitted(
    top: &std::path::Path,
    evidence: &std::ffi::OsStr,
    record: &std::ffi::OsStr,
    seal: &std::ffi::OsStr,
) -> Result<String, crate::hit_gate::Refusal> {
    use std::ffi::OsString;

    use crate::hit_gate::{Form, Refusal, found_no_room, read_file};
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
            if found_no_room(&error) {
                return Refusal::unfit();
            }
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
    use std::ffi::OsStr;
    use std::fs::File;
    use std::path::Path;

    use super::{admitted, refused};
    use crate::heap::{asked, limited, refusals};
    use crate::hit_gate::Refusal;
    use crate::hit_gate::test_support::{plain_scratch, sparse};
    use crate::text::Text;

    /// The line of a marked refusal is the tool's fixed text, for which `refused` asks nothing of
    /// the allocator. Every other refusal keeps its formatted line, an unmarked fault with an empty
    /// sentence among them.
    #[test]
    fn the_line_of_a_marked_refusal_is_fixed_text_that_asks_nothing_of_the_allocator() {
        let mark = Refusal::unfit();
        let (line, bytes) = asked(|| refused(&mark));
        assert_eq!(line, "readiness-admission: not enough memory\n");
        assert_eq!(bytes, 0, "bytes asked");
        let worded = Refusal::refused(Text::from("the stated record 'r' is unreadable: gone"));
        assert_eq!(
            refused(&worded),
            "readiness-admission: the stated record 'r' is unreadable: gone\n"
        );
        assert_eq!(
            refused(&Refusal::fault(Text::new())),
            "readiness-admission: \n"
        );
    }

    /// A stated record of 64 MiB is read under a limit of 32 MiB, above every request of the reads
    /// and parses of the two pinned files ahead of it: the one refused request is the record's
    /// buffer, and the refusal is marked and names no file.
    #[test]
    fn a_stated_record_whose_bytes_find_no_room_is_the_marked_refusal() {
        const LIMIT: usize = 32 << 20;
        let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scratch = plain_scratch("readiness-admission-record");
        let record = scratch.0.join("record.json");
        sparse(
            &File::create(&record).expect("the record is made"),
            2 * LIMIT as u64,
        );
        let (evidence, seal) = (OsStr::new("evidence"), OsStr::new("seal"));
        let (outcome, turned_back) = limited(LIMIT, || {
            refusals(|| admitted(&top, evidence, record.as_os_str(), seal))
        });
        let refusal = outcome.expect_err("the record's bytes find no room");
        assert!(refusal.is_unfit(), "{refusal:?}");
        assert_eq!(turned_back, 1, "requests the limit refused");
    }
}
