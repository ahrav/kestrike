//! The `sim-host` command line: one subcommand and its flags, parsed into
//! a [`Command`] whose values are already range-checked. A refused command
//! line exits [`EXIT_USAGE`] behind its cause and [`HELP`], and `--help` or
//! `-h` as the only word asks for [`USAGE`].

use std::collections::BTreeMap;
use std::path::PathBuf;

pub const USAGE: &str = "\
usage: sim-host run --state DIR --bucket NAME [HOST OPTIONS] [--disk-reserve BYTES]
           [--system-memory BYTES]
       sim-host check --bucket NAME [HOST OPTIONS] [--system-memory BYTES]
       sim-host status --state DIR
       sim-host retire --state DIR --build ID
       sim-host retire --state DIR --build ID --root CAMPAIGN --finding FINDING
           --dispositions COUNT
       sim-host publish --checkout DIR --state DIR --bucket NAME [--interval SECONDS]
       sim-host report --bucket NAME [--build ID]
       sim-host watch --bucket NAME --state DIR [--interval SECONDS]
           [--cache-reserve BYTES]
       sim-host --help

HOST OPTIONS:
  --cgroup DIR            the unit's delegated cgroup, an absolute path
                          without `..` (default: this process's cgroup-v2
                          group)
  --confirm-slots N       attempts `campaign confirm` runs at once, at
                          least 1 (default 8)
  --system-cores N        cores left to the system (default 4)

  --disk-reserve BYTES    free bytes below which a stint is skipped
                          (default 68719476736, 64 GiB)
  --system-memory BYTES   memory check and run leave to the system, the
                          runner and the controllers (default 4294967296,
                          4 GiB)
  --interval SECONDS      seconds publish waits after each pass,
                          and watch after each cycle, 1 to 4294967295
                          (default 60 for publish, 300 for watch)
  --cache-reserve BYTES   free bytes on the watch's state filesystem below
                          which a cycle removes every cache entry; an
                          entry is stored only beside twice as many
                          (default 2147483650, 2 GiB and 2 bytes)

run keeps the host sweeping until SIGTERM or SIGINT, then exits 0 after
its children stop. Until a stop is requested it starts an upload of its
health record to hosts/<instance-id>/health.json at least every half
stint length and every 300 seconds while its poll runs, and at a stop it
stores a record in phase stopped last; the host's role needs write
access to its own hosts/<instance-id>/. NOT KEPT on the input that
a_slow_record_put_delays_the_next_one_until_it_ends plays: an upload
starts later while the upload before it has not ended. NOT KEPT on the
input that
each_record_put_follows_its_save_and_a_raised_stint_is_stored_once_a_record_saves
plays: an upload starts later while the local record cannot be written.
Its --state is an absolute path.
It exits
2 when it cannot start: another runner holds the state directory or
serves the instance, or the
instance id, the state, the cgroup layout or the signal handlers fail. It
exits 1 when a stint ends with an error, such as a failed write of its
state; a new root that cannot be recorded pauses the runner in phase
blocked instead. check reads assignment.json from the bucket, prints the
partition and exits 0, or 2 when it refuses it or standard output refuses
the partition. status prints the health
record and exits 0, 1 for a warning, 2 for a critical condition, or 3
when standard output refuses a record whose verdict alone exits 0.
publish stores each new head of verified once, until SIGTERM or SIGINT, and
keeps its record at publisher.json: running with the pass's step while a
pass runs, and how the last pass ended otherwise.
report prints the host set's totals, one row per host under hosts and one
count per host state under host_counts, and exits 0, 1 for a flag, 2 for
a silent or unhealthy host, a root flagged alarm, no_pass, unreached,
no_window or blocker or a publisher or watch flag, or 3 when the bucket
cannot be read. A publisher flag is raised for a publisher.json whose
outcome is refused, skipped or failed or that is older than twice its
interval plus 120 seconds, and a watch flag for a reports/latest.json
older than twice its interval plus its cycle's seconds. A host is missing (1) when its record cannot be
read or parsed or contradicts its key, or when it uploads snapshots with
no record; silent (2) when its record has a stint length of 1 to
4294967295 seconds and is older than two of them; stopped, with no flag,
when such a fresh record has phase stopped; unhealthy (2) when its record
has no such stint length; and else unhealthy (2), degraded (1) or active
by its status verdict. A planned restart raises no flag while the stored
record stays within two stint lengths of its written. Deleting a host's
record retires the host once its newest snapshot is older than two stint
lengths. --build ID, a build's SHA-256 in lowercase hex, limits the
totals and the per-root flags to that build's roots; host flags, the
publisher and watch flags and
unreadable envelopes of every build still set the exit code. watch runs
one cycle, waits --interval seconds and repeats, until SIGTERM or SIGINT,
then exits 0. Each cycle that reaches its report step replaces
reports/latest.json once with the report document, the watch's interval,
the cycle's seconds up to that put, the whole seconds of the cycle before
it and the second written. The watch creates one events/failure-<id>.json per new failure
identity, holding its profile, key, build, count, roots and rerun line;
one events/hosts-<unix seconds>.json per cycle in which a host turned
unhealthy, silent or missing, listing each opened alert with its host
and reasons; and one events/digest-<yyyy-mm-dd>.json per UTC day, with
the host counts, build totals, known identities and flag counts. It exits 2 when it cannot
start: another watch holds the state directory, the state directory or
the signal handlers fail, or events/failure- lists more than 1048576
objects. Its role lists and reads the bucket and writes only under
reports/ and events/, with no delete. The bucket keeps every
events/failure-* object: a deleted record makes the watch announce its
identity again once the watch restarts and a report still lists it. One
state directory, with its cache and its open alerts, serves one bucket.
The watch runs on its own host with its own role, shared with no runner or
publisher. A usage error exits 64.

retire lists or resolves the findings of the roots of build ID that
this instance created, other than the current root and a root marked
deleting, while the runner keeps running. Both forms take no lock of
the state directory. They read the instance id, check that the state
directory, and each of its builds, builds/ID, builds/ID/archive,
assignments and roots that
stands, is private to this user, check the build's record, archive and
binary, which another user must not be able to change, and read
state.json, under the same rule, and the stored copy of the assignment
that state.json names; they exit 2, with one line on
standard error and no disposition written, when one of these fails, when
state.json names no copy, when the copy names build ID, so the host
has not moved to another build, or, with --root, when confirm/state of
that root is no private directory or retire had seen a stop request at
its last look ahead of the listing or of dispose. Without --root, retire prints those
roots, each with its confirmation, its pending flag and the listing
its build's `campaign findings` printed, and writes nothing; it exits
0, 1 when the listing of a root failed, which names that root with
the error, or 2 when the document could not be written to standard
output. With --root CAMPAIGN --finding FINDING --dispositions COUNT,
retire exits 2 unless CAMPAIGN is one of those roots. COUNT is the
number of entries under dispositions of FINDING's row in the listing
the decision was made on. retire runs the build's `campaign findings`
on that root's confirm/state once more, exits 2 where that listing
fails or holds no one row of FINDING with its dispositions, and exits
15, with one line on standard error and no disposition written, where
the row holds another number of dispositions than COUNT. It then runs
the build's
`campaign dispose` once on that root's confirm/state, with the
disposition resolved and the evidence `the assignment moved to build`
followed by the build the copy names, and passes on both output
streams of a dispose that exited by itself; where one of its own
streams cannot be written, it says so on standard error and keeps the
exit. It exits 0 when dispose
exited 0, 12 when dispose refused the
call (its exit 2), 13 when another process holds the lock of
confirm/state (3), 14 when dispose holds (4), ahead of its write or
behind it, and 10, with a line that
names the cause, when dispose ended in any other way, so the outcome
of the write is unknown; where retire ended dispose at its wait or a
stop, or gave up on its output, it prints that line alone. A usage
error of retire exits 64.

SIM_HOST_METADATA=HOST:PORT names the instance metadata service; unset, it
is 169.254.169.254:80. A simulation host leaves it unset.

--help or -h, as the only word, prints this text on standard output and
exits 0, or 2 where it is not written whole. A refused command line
prints its cause and, behind it, the line that names --help, on standard
error, and exits 64. A flag's value is the next word, of at least one
byte and none of the command's own flags: an empty value and a flag in a
value's place are refused, and a relative path of a flag's name is given
behind ./, as --state ./--bucket.
";

/// The line a refused command line prints behind its cause. The refusal
/// prints no line of [`USAGE`]: the cause stands two lines above the
/// reader's prompt, and a unit that restarts a refused command line logs
/// the cause and this line for each start.
pub const HELP: &str = "sim-host --help prints the commands and their options";

pub const EXIT_USAGE: u8 = 64;
pub const DEFAULT_CONFIRM_SLOTS: u64 = 8;
pub const DEFAULT_SYSTEM_CORES: u64 = 4;
pub const DEFAULT_DISK_RESERVE: u64 = 64 << 30;
pub const DEFAULT_SYSTEM_MEMORY: u64 = 4 << 30;
pub const DEFAULT_INTERVAL: u64 = 60;
pub const DEFAULT_WATCH_INTERVAL: u64 = 300;
/// The free bytes a watch cycle's writes other than its cache entries need
/// on the state filesystem: `LIST_BOUND + 1` bytes for the largest
/// download, one byte past the suspect list's bound, and `LIST_BOUND + 1`
/// bytes for the staged report, event and alert bodies together.
pub const DEFAULT_CACHE_RESERVE: u64 = 2 * (crate::snapshot::LIST_BOUND + 1);

#[derive(Clone, Debug, PartialEq)]
pub struct Host {
    pub bucket: String,
    pub cgroup: Option<PathBuf>,
    pub confirm_slots: u64,
    pub system_cores: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub state: PathBuf,
    pub disk_reserve: u64,
    pub system_memory: u64,
    pub host: Host,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub host: Host,
    pub system_memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Publish {
    pub checkout: PathBuf,
    pub state: PathBuf,
    pub bucket: String,
    pub interval: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Watch {
    pub bucket: String,
    pub state: PathBuf,
    pub interval: u64,
    /// The free bytes the state filesystem keeps beside the cache. A cycle
    /// that starts with fewer removes every cache entry, and an entry is
    /// stored only while its bytes and twice this many are free.
    pub cache_reserve: u64,
}

/// `retire` resolves `finding` under `root` with one `campaign dispose`,
/// provided the preceding `campaign findings` listing contains exactly
/// one row for `finding` with `dispositions` disposition entries.
#[derive(Clone, Debug, PartialEq)]
pub struct Disposal {
    pub root: String,
    pub finding: String,
    pub dispositions: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Retire {
    pub state: PathBuf,
    pub build: String,
    /// `retire` lists the selected roots when `disposal` is `None`.
    pub disposal: Option<Disposal>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `--help` or `-h` as the only word: the binary prints [`USAGE`].
    Help,
    Run(Run),
    Check(Check),
    Status {
        state: PathBuf,
    },
    Retire(Retire),
    Publish(Publish),
    Report {
        bucket: String,
        build: Option<String>,
    },
    Watch(Watch),
}

#[derive(Clone, Copy)]
enum Kind {
    Run,
    Check,
    Status,
    Retire,
    Publish,
    Report,
    Watch,
}

pub fn parse(args: &[String]) -> Result<Command, String> {
    let (command, rest) = args.split_first().ok_or("no command")?;
    if matches!(command.as_str(), "--help" | "-h") {
        // `--help` with further words is refused for those words: read as
        // an unknown command, it would be sent to `--help` by the
        // refusal's second line.
        return match rest.first() {
            None => Ok(Command::Help),
            Some(next) => Err(format!("{command} stands alone, and {next:?} follows it")),
        };
    }
    let (kind, allowed): (Kind, &[&str]) = match command.as_str() {
        "run" => (
            Kind::Run,
            &[
                "--state",
                "--bucket",
                "--cgroup",
                "--confirm-slots",
                "--system-cores",
                "--disk-reserve",
                "--system-memory",
            ],
        ),
        "check" => (
            Kind::Check,
            &[
                "--bucket",
                "--cgroup",
                "--confirm-slots",
                "--system-cores",
                "--system-memory",
            ],
        ),
        "status" => (Kind::Status, &["--state"]),
        "retire" => (
            Kind::Retire,
            &[
                "--state",
                "--build",
                "--root",
                "--finding",
                "--dispositions",
            ],
        ),
        "publish" => (
            Kind::Publish,
            &["--checkout", "--state", "--bucket", "--interval"],
        ),
        "report" => (Kind::Report, &["--bucket", "--build"]),
        "watch" => (
            Kind::Watch,
            &["--bucket", "--state", "--interval", "--cache-reserve"],
        ),
        other => return Err(format!("unknown command {other:?}")),
    };
    let mut values = BTreeMap::new();
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        if !allowed.contains(&flag.as_str()) {
            // `--state=DIR` names a flag of the command, so the refusal says
            // how the flag takes its value.
            if let Some((name, _)) = flag.split_once('=')
                && allowed.contains(&name)
            {
                return Err(format!(
                    "{command} takes {name} and its value as two words, and {flag:?} is one"
                ));
            }
            return Err(format!("{command} takes no {flag:?}"));
        }
        let value = rest.next().ok_or_else(|| format!("{flag} needs a value"))?;
        // A word that is one of the command's own flags is no value: taken
        // as one, it would leave the refusal to name a later word, or pass
        // as a bucket's name.
        if allowed.contains(&value.as_str()) {
            return Err(format!("{flag} needs a value, and {value} follows it"));
        }
        // A value of no bytes, as an unset variable in quotes gives, would
        // name the current directory as the state directory of `status`
        // and of `retire`.
        if value.is_empty() {
            return Err(format!("{flag} needs a value, and the one given is empty"));
        }
        if values.insert(flag.as_str(), value.as_str()).is_some() {
            return Err(format!("{flag} is given twice"));
        }
    }
    let text = |flag: &str| {
        values
            .get(flag)
            .map(|value| (*value).to_owned())
            .ok_or_else(|| format!("{command} needs {flag}"))
    };
    let path = |flag: &str| text(flag).map(PathBuf::from);
    let number = |flag: &str, default: u64| {
        values.get(flag).map_or(Ok(default), |value| {
            value
                .parse::<u64>()
                .map_err(|_| format!("{flag} {value:?} is no whole number"))
        })
    };
    let bucket = || {
        let bucket = text("--bucket")?;
        if bucket.is_empty()
            || !bucket.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-".contains(&byte)
            })
        {
            return Err(format!("--bucket {bucket:?} is no bucket name"));
        }
        Ok(bucket)
    };
    let host = || -> Result<Host, String> {
        let host = Host {
            bucket: bucket()?,
            cgroup: values.get("--cgroup").map(PathBuf::from),
            confirm_slots: number("--confirm-slots", DEFAULT_CONFIRM_SLOTS)?,
            system_cores: number("--system-cores", DEFAULT_SYSTEM_CORES)?,
        };
        if host.confirm_slots == 0 {
            return Err("--confirm-slots must be at least 1".into());
        }
        if let Some(dir) = &host.cgroup
            && !crate::cgroup::is_plain_absolute(dir)
        {
            return Err(format!(
                "--cgroup {} must be an absolute path without `..`",
                dir.display()
            ));
        }
        Ok(host)
    };
    // The refusal quotes the value and states the form, so a digest in
    // capitals, cut short or behind `sha256:` is told from a wrong name.
    let digest = |build: &str| match crate::file::is_sha256(build) {
        true => Ok(()),
        false => Err(format!(
            "--build {build:?} is not a build's SHA-256, 64 lowercase hexadecimal digits"
        )),
    };
    let interval = |default: u64| {
        let interval = number("--interval", default)?;
        if (1..=crate::assignment::SECONDS_MAX).contains(&interval) {
            Ok(interval)
        } else {
            Err(format!(
                "--interval {interval} is not 1 to {}",
                crate::assignment::SECONDS_MAX
            ))
        }
    };
    match kind {
        Kind::Run => {
            let state = path("--state")?;
            if !state.is_absolute() {
                return Err(format!(
                    "--state {} must be an absolute path",
                    state.display()
                ));
            }
            Ok(Command::Run(Run {
                state,
                disk_reserve: number("--disk-reserve", DEFAULT_DISK_RESERVE)?,
                system_memory: number("--system-memory", DEFAULT_SYSTEM_MEMORY)?,
                host: host()?,
            }))
        }
        Kind::Check => Ok(Command::Check(Check {
            host: host()?,
            system_memory: number("--system-memory", DEFAULT_SYSTEM_MEMORY)?,
        })),
        Kind::Status => Ok(Command::Status {
            state: path("--state")?,
        }),
        Kind::Retire => {
            let build = text("--build")?;
            digest(&build)?;
            let disposal = match (
                values.get("--root"),
                values.get("--finding"),
                values.get("--dispositions"),
            ) {
                (Some(root), Some(finding), Some(_)) => Some(Disposal {
                    root: (*root).to_owned(),
                    finding: (*finding).to_owned(),
                    dispositions: number("--dispositions", 0)?,
                }),
                (None, None, None) => None,
                _ => {
                    return Err("retire takes --root, --finding and --dispositions together".into());
                }
            };
            Ok(Command::Retire(Retire {
                state: path("--state")?,
                build,
                disposal,
            }))
        }
        Kind::Publish => Ok(Command::Publish(Publish {
            checkout: path("--checkout")?,
            state: path("--state")?,
            bucket: bucket()?,
            interval: interval(DEFAULT_INTERVAL)?,
        })),
        Kind::Watch => Ok(Command::Watch(Watch {
            bucket: bucket()?,
            state: path("--state")?,
            interval: interval(DEFAULT_WATCH_INTERVAL)?,
            cache_reserve: number("--cache-reserve", DEFAULT_CACHE_RESERVE)?,
        })),
        Kind::Report => {
            let build = values.get("--build").map(|build| (*build).to_owned());
            build.as_deref().map_or(Ok(()), digest)?;
            Ok(Command::Report {
                bucket: bucket()?,
                build,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    /// The arguments after the program of a unit file's `ExecStart` line,
    /// with the bucket placeholder replaced by a bucket name.
    fn exec_start(unit: &str) -> Vec<String> {
        let line = unit
            .lines()
            .find_map(|line| line.strip_prefix("ExecStart="))
            .expect("the unit has an ExecStart line");
        let mut words = args(&line.replace("SIM_BUCKET", "sims"));
        assert_eq!(words.remove(0), "/usr/local/bin/sim-host");
        words
    }

    #[test]
    fn the_shipped_units_pass_arguments_the_command_line_accepts() {
        let Ok(Command::Run(run)) = parse(&exec_start(include_str!("../sim-host.service"))) else {
            panic!("the runner unit runs `run`");
        };
        assert_eq!(run.host.confirm_slots, 1);
        assert_eq!(run.host.system_cores, 0);
        assert_eq!(run.disk_reserve, 16 << 30);
        let publish = exec_start(include_str!("../sim-host-publish.service"));
        assert_eq!(publish[0], "publish");
        assert!(matches!(parse(&publish), Ok(Command::Publish(_))));
        let Ok(Command::Watch(watch)) =
            parse(&exec_start(include_str!("../sim-host-watch.service")))
        else {
            panic!("the watch unit runs `watch`");
        };
        assert_eq!(
            watch.cache_reserve, DEFAULT_CACHE_RESERVE,
            "the watch unit keeps the default reserve"
        );
    }

    #[test]
    fn each_command_takes_its_flags_and_refuses_others() {
        let Ok(Command::Run(run)) = parse(&args(
            "run --state /s --bucket sims --confirm-slots 2 --disk-reserve 10",
        )) else {
            panic!("run parses");
        };
        assert_eq!(run.host.confirm_slots, 2);
        assert_eq!(run.host.system_cores, DEFAULT_SYSTEM_CORES);
        assert_eq!(run.disk_reserve, 10);
        assert!(parse(&args("status --state /s")).is_ok());
        for help in ["--help", "-h"] {
            assert_eq!(parse(&args(help)), Ok(Command::Help), "{help}");
        }
        for (line, cause) in [
            (
                "--help status",
                "--help stands alone, and \"status\" follows it",
            ),
            ("-h -h", "-h stands alone, and \"-h\" follows it"),
        ] {
            assert_eq!(parse(&args(line)), Err(cause.to_owned()), "{line}");
        }
        let Ok(Command::Check(check)) =
            parse(&args("check --bucket sims --cgroup /g --system-memory 5"))
        else {
            panic!("check parses");
        };
        assert_eq!(check.system_memory, 5);
        assert_eq!(check.host.confirm_slots, DEFAULT_CONFIRM_SLOTS);
        assert!(parse(&args("publish --checkout /c --state /s --bucket sims")).is_ok());
        assert!(parse(&args("report --bucket sims")).is_ok());
        let retired = "b".repeat(64);
        assert_eq!(
            parse(&args(&format!("retire --state /s --build {retired}"))),
            Ok(Command::Retire(Retire {
                state: "/s".into(),
                build: retired.clone(),
                disposal: None,
            })),
            "retire without --root lists and names no finding"
        );
        assert_eq!(
            parse(&args(&format!(
                "retire --finding f1 --dispositions 2 --root sim.i-0123abcd.00 --build {retired} \
                 --state s"
            ))),
            Ok(Command::Retire(Retire {
                state: "s".into(),
                build: retired.clone(),
                disposal: Some(Disposal {
                    root: "sim.i-0123abcd.00".into(),
                    finding: "f1".into(),
                    dispositions: 2,
                }),
            })),
            "retire with --root, --finding and --dispositions names the three, in any order"
        );
        assert_eq!(
            parse(&args("watch --bucket sims --state /w")),
            Ok(Command::Watch(Watch {
                bucket: "sims".into(),
                state: "/w".into(),
                interval: 300,
                cache_reserve: 2_147_483_650,
            })),
            "the watch waits 300 seconds and keeps 2 GiB and 2 bytes free by default"
        );
        for reserve in [0, u64::MAX] {
            let line = format!("watch --bucket sims --state /w --cache-reserve {reserve}");
            assert!(
                matches!(
                    parse(&args(&line)),
                    Ok(Command::Watch(Watch { cache_reserve, .. })) if cache_reserve == reserve
                ),
                "{line}"
            );
        }
        let Ok(Command::Publish(publish)) =
            parse(&args("publish --checkout /c --state /s --bucket sims"))
        else {
            panic!("publish parses");
        };
        assert_eq!(publish.interval, 60, "the publisher keeps its default");
        for interval in [1, 4_294_967_295] {
            assert!(
                matches!(
                    parse(&args(&format!("watch --bucket sims --state /w --interval {interval}"))),
                    Ok(Command::Watch(Watch { interval: parsed, .. })) if parsed == interval
                ),
                "--interval {interval}"
            );
        }
        let build = "a".repeat(64);
        assert!(matches!(
            parse(&args(&format!("report --bucket sims --build {build}"))),
            Ok(Command::Report { build: Some(parsed), .. }) if parsed == build
        ));
        assert!(
            parse(&args(
                "publish --checkout /c --state /s --bucket sims --interval 4294967295"
            ))
            .is_ok()
        );
        for refused in [
            "",
            "help",
            "status --help",
            "sweep --state /s",
            "status --state /s --state /t",
            "status --bucket sims",
            "status",
            "run --state /s",
            "run --state s --bucket sims",
            "run --state ./s --bucket sims",
            "run --state /s --bucket Sims",
            "run --state /s --bucket sims --confirm-slots 0",
            "check --bucket sims --confirm-slots 0",
            "check --bucket sims --system-cores many",
            "check --bucket sims --cgroup sim-host.service",
            "run --state /s --bucket sims --cgroup /sys/fs/cgroup/../g",
            "publish --checkout /c --state /s --bucket sims --interval 0",
            "report --bucket sims --build latest",
            "publish --checkout /c --state /s --bucket sims --interval 4294967296",
            "watch --bucket sims --state /w --interval 0",
            "watch --bucket sims --state /w --interval 4294967296",
            "watch --bucket sims --state /w --checkout /c",
            "watch --bucket sims --state /w --cache-reserve many",
            "watch --bucket sims --state /w --cache-reserve 18446744073709551616",
            "report --bucket sims --cache-reserve 0",
            "watch --bucket sims",
            "watch --state /w",
            "retire --state /s",
            "retire --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "retire --state /s --build latest",
            "retire --state /s --build BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --finding f1",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r --finding",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r --finding f1",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --dispositions 0",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r --finding f1 --dispositions -1",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r --finding f1 --dispositions one",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --bucket sims",
            "retire --state /s --build bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb --root r --root q --finding f1 --dispositions 0",
        ] {
            assert!(parse(&args(refused)).is_err(), "{refused:?} is refused");
        }
    }

    /// A value of no bytes is refused for every flag, a path's, a name's
    /// and a number's alike. As a path it would name the current
    /// directory: `status --state "$STATE"` with the variable unset would
    /// judge the record of the directory the shell stands in.
    #[test]
    fn a_value_of_no_bytes_is_refused_as_a_missing_value() {
        let build = "b".repeat(64);
        let lines: [(&[&str], &str); 7] = [
            (&["status", "--state", ""], "--state"),
            (&["retire", "--state", "", "--build", &build], "--state"),
            (
                &[
                    "retire",
                    "--state",
                    "/s",
                    "--build",
                    &build,
                    "--root",
                    "",
                    "--finding",
                    "f1",
                    "--dispositions",
                    "0",
                ],
                "--root",
            ),
            (&["report", "--bucket", ""], "--bucket"),
            (
                &["check", "--bucket", "sims", "--system-cores", ""],
                "--system-cores",
            ),
            (
                &[
                    "publish",
                    "--checkout",
                    "",
                    "--state",
                    "/s",
                    "--bucket",
                    "sims",
                ],
                "--checkout",
            ),
            (&["watch", "--bucket", "sims", "--state", ""], "--state"),
        ];
        for (words, flag) in lines {
            let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            assert_eq!(
                parse(&words),
                Err(format!("{flag} needs a value, and the one given is empty")),
                "{words:?}"
            );
        }
    }

    /// A flag joined to its value by `=` is refused with the form the flag
    /// takes, where the word ahead of the `=` is a flag of the command;
    /// any other word is refused as one the command does not take.
    #[test]
    fn a_flag_joined_to_its_value_is_told_to_stand_as_two_words() {
        for (line, cause) in [
            (
                "status --state=/data/sim-host",
                "status takes --state and its value as two words, and \
                 \"--state=/data/sim-host\" is one",
            ),
            (
                "report --bucket=sims",
                "report takes --bucket and its value as two words, and \"--bucket=sims\" is one",
            ),
            (
                "report --state=/data/sim-host",
                "report takes no \"--state=/data/sim-host\"",
            ),
        ] {
            assert_eq!(parse(&args(line)), Err(cause.to_owned()), "{line}");
        }
    }

    /// The refusal of a `--build` quotes what it read and states the form,
    /// so a digest in capitals, a digit short or behind `sha256:`, which
    /// reads as a SHA-256 to the eye, shows what it lacks.
    #[test]
    fn a_refused_build_is_quoted_with_the_form_it_lacks() {
        let capitals = "B".repeat(64);
        let short = "b".repeat(63);
        let prefixed = format!("sha256:{}", "b".repeat(64));
        for (line, build) in [
            ("retire --state /s --build latest".to_owned(), "latest"),
            ("report --bucket sims --build latest".to_owned(), "latest"),
            (format!("retire --state /s --build {capitals}"), &*capitals),
            (format!("report --bucket sims --build {short}"), &*short),
            (format!("retire --state /s --build {prefixed}"), &*prefixed),
        ] {
            assert_eq!(
                parse(&args(&line)),
                Err(format!(
                    "--build \"{build}\" is not a build's SHA-256, 64 lowercase hexadecimal digits"
                )),
                "{line}"
            );
        }
    }

    /// A flag that one of the command's flags follows lacks its value, and
    /// the refusal names that flag. Read as the value, the second flag
    /// would pass as a bucket's name, or leave the refusal to the word
    /// behind it: the unit's line with an empty bucket would be refused
    /// for its `1`.
    #[test]
    fn a_flag_that_another_flag_follows_is_named_as_lacking_its_value() {
        for (line, cause) in [
            (
                "run --state --bucket sims",
                "--state needs a value, and --bucket follows it",
            ),
            (
                "run --state /data/sim-host --bucket --confirm-slots 1 --system-cores 0 \
                 --disk-reserve 17179869184",
                "--bucket needs a value, and --confirm-slots follows it",
            ),
            (
                "check --bucket --system-cores",
                "--bucket needs a value, and --system-cores follows it",
            ),
            (
                "report --bucket --build",
                "--bucket needs a value, and --build follows it",
            ),
        ] {
            assert_eq!(parse(&args(line)), Err(cause.to_owned()), "{line}");
        }
        assert_eq!(
            parse(&args("status --state --bucket")),
            Ok(Command::Status {
                state: "--bucket".into()
            }),
            "a word that is no flag of the command is a value"
        );
    }
}
