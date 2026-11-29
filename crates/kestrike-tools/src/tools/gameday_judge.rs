//! `run` ignores `SIGXFSZ` so a record write at the file size limit can return `EFBIG`.

pub const NAME: &str = "gameday-judge";

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: gameday-judge [-h] --evidence EVIDENCE --record RECORD [--catalog CATALOG] \
[--profiles PROFILES] [--identity]";

#[cfg(target_os = "linux")]
const HELP: &str = "usage: gameday-judge [-h] --evidence EVIDENCE --record RECORD [--catalog CATALOG] \
[--profiles PROFILES] [--identity]

Judge one run of GD-2 from its evidence directory.

optional arguments:
  -h, --help           show this help message and exit
  --evidence EVIDENCE  the evidence directory
  --record RECORD      the run record to create
  --catalog CATALOG    the game-day catalog (default: verification/readiness/gamedays.json of the tree)
  --profiles PROFILES  the fault-injection profiles (default: scripts/fis-profiles.json of the tree)
  --identity           print the SHA-256 of the running image before the evidence is read
";

#[cfg(target_os = "linux")]
const OPTIONS: [crate::args::Opt; 6] = {
    use crate::args::{Kind, Opt, any};
    [
        Opt {
            names: &["-h", "--help"],
            kind: Kind::Help,
        },
        Opt {
            names: &["--evidence"],
            kind: Kind::Value {
                required: true,
                check: any,
            },
        },
        Opt {
            names: &["--record"],
            kind: Kind::Value {
                required: true,
                check: any,
            },
        },
        Opt {
            names: &["--catalog"],
            kind: Kind::Value {
                required: false,
                check: any,
            },
        },
        Opt {
            names: &["--profiles"],
            kind: Kind::Value {
                required: false,
                check: any,
            },
        },
        Opt {
            names: &["--identity"],
            kind: Kind::Flag,
        },
    ]
};

#[cfg(target_os = "linux")]
pub fn run(top: &std::path::Path, args: &[std::ffi::OsString]) -> u8 {
    use std::io::{self, Write};

    use crate::args::{Parsed, Prefixes, Reader};
    use crate::gameday::{CATALOG, Command, PROFILES, RecordDisk, command};

    let (mut out, mut err) = (io::stdout(), io::stderr());
    if let Err(error) = crate::process::ignore_file_size_signal() {
        let line = format!("{NAME}: SIGXFSZ is not ignored: {error}; no record written\n");
        let _ = err.write_all(line.as_bytes());
        return 2;
    }
    let reader = Reader::new(NAME, USAGE, HELP, Prefixes::Select, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(help) => {
            let Err(error) = out.write_all(help.as_bytes()).and_then(|()| out.flush()) else {
                return 0;
            };
            let _ = err.write_all(format!("{NAME}: standard output: {error}\n").as_bytes());
            return 120;
        }
        Parsed::Refused { code, text } => {
            let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
            return code;
        }
    };
    let given = |name: &str, tracked: &str| {
        values
            .get(name)
            .map_or_else(|| top.join(tracked), std::path::PathBuf::from)
    };
    let (catalog, profiles) = (given("--catalog", CATALOG), given("--profiles", PROFILES));
    let request = Command {
        evidence: values.get("--evidence").expect("--evidence is required"),
        record: values.get("--record").expect("--record is required"),
        catalog: &catalog,
        profiles: &profiles,
        identity: values.flag("--identity"),
    };
    std::panic::set_hook(Box::new(|_| {}));
    command(top, &request, &RecordDisk, &mut out, &mut err)
}

#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"gameday-judge: error: the judge needs Linux\n");
    2
}
