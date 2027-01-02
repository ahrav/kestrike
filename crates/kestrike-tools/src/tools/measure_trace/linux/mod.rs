//! An error from `trace::run` is printed ahead of the second read of the source trees, whose `tar` writes to the same error stream: it can ask for a reboot of the host.

use std::ffi::{OsStr, OsString};
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

mod evidence;
#[cfg(test)]
mod tests;
mod trace;

use super::NAME;

const MEASURE: &str = "measure";
const USAGE: &str = "usage: measure-trace CHECKOUT BINARY NEW_EVIDENCE_DIR SECONDS, BINARY the built \
                     kestrike-measure; SECONDS stays at or above KESTRIKE_CELL_LIMIT_S plus 300 \
                     seconds and at or below 604800, so the highest limit that can be traced is \
                     604500; where a signal or that bound ended the run, or the run did not end at 0 \
                     and nothing shows that no owner was left, reboot the host, by a platform reset \
                     and no kexec, before you bind its drive again; on the measurement road this \
                     tool stands behind measure-host and ahead of measure-judge: \
                     docs/agents/tools.md, section The measurement road.";
const LIMIT: &str = "KESTRIKE_CELL_LIMIT_S";
/// `SLACK_S` is the distance that the usage text of `campaign-perf/bench/check/src/main.rs` asks between an owner's limit and the bound that kills it. That package stands in a workspace of its own and holds the number in that text alone.
const SLACK_S: u64 = 300;
/// `MOST_S` is the highest bound that this tool takes and the highest limit that the measured owner takes.
const MOST_S: u64 = 604_800;
/// `REFUSED` ends each run that is no passed one, whatever the lines ahead of it say of its parts.
const REFUSED: &str = "measure trace refused";
type Fault = Box<dyn std::error::Error>;

struct Run {
    checkout: PathBuf,
    top: PathBuf,
    exe: PathBuf,
    tools: PathBuf,
    out: PathBuf,
    seconds: u64,
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    match Run::parse(args).and_then(Run::check) {
        Ok(()) => {
            println!("measure trace passed");
            0
        }
        Err(error) => {
            eprintln!("{NAME}: {error}");
            1
        }
    }
}

fn directory(path: &Path) -> Result<PathBuf, Fault> {
    let canonical = path.canonicalize()?;
    if canonical.is_dir() {
        Ok(canonical)
    } else {
        Err(format!("{path:?} is not a directory").into())
    }
}

fn env_path(name: &str) -> Result<PathBuf, Fault> {
    let path = std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    path.ok_or_else(|| format!("{name} must name an absolute path").into())
}

/// `both` puts two errors on a line each, the first one's ahead.
fn both<T>(first: Result<T, Fault>, second: Result<(), Fault>) -> Result<T, Fault> {
    match (first, second) {
        (Err(first), Err(second)) => Err(format!("{first}\n{NAME}: {second}").into()),
        (first, second) => second.and(first),
    }
}

impl Run {
    fn parse(args: &[OsString]) -> Result<Self, Fault> {
        let [checkout, exe, out, seconds] = args else {
            return Err(USAGE.into());
        };
        let whole = |text: &OsStr| {
            let number = text.to_str().and_then(|text| text.parse::<u64>().ok());
            number.filter(|number| (1..=MOST_S).contains(number))
        };
        let seconds = whole(seconds).ok_or_else(|| format!("SECONDS must be in 1..={MOST_S}"))?;
        let limit = std::env::var_os(LIMIT).ok_or_else(|| format!("{LIMIT} is unset"))?;
        let digits = limit.as_encoded_bytes().iter().all(u8::is_ascii_digit);
        let limit = whole(&limit).filter(|_| digits).ok_or_else(|| {
            format!(
                "{LIMIT} reads {limit:?}, no whole number of seconds in digits alone, 1 to {MOST_S}"
            )
        })?;
        let least = limit + SLACK_S;
        if least > MOST_S {
            return Err(format!(
                "{LIMIT} reads {limit}, and no bound serves it: SECONDS stays at or above it plus \
                 {SLACK_S} seconds and at or below {MOST_S}"
            )
            .into());
        }
        if seconds < least {
            return Err(format!(
                "SECONDS stays at or above {LIMIT} plus {SLACK_S} seconds, here {least}, and reads {seconds}"
            )
            .into());
        }
        let checkout = directory(Path::new(checkout))?;
        let top = directory(&env_path("KESTRIKE_CELL_TOP")?)?;
        let exe = Path::new(exe).canonicalize()?;
        let tools = env_path("KESTRIKE_CELL_TOOLS")?.canonicalize()?;
        let requested = Path::new(out);
        let parent = directory(
            requested
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let name = requested
            .file_name()
            .ok_or("evidence path has no final component")?;
        let out = parent.join(name);
        if out.starts_with(&checkout) || out.starts_with(&top) {
            return Err("evidence directory must stand outside both source trees".into());
        }
        DirBuilder::new().mode(0o700).create(&out)?;
        println!("{}", out.display());
        Ok(Self {
            checkout,
            top,
            exe,
            tools,
            out,
            seconds,
        })
    }

    fn check(self) -> Result<(), Fault> {
        let identity = evidence::Identity::read(&self, std::env::vars_os())?;
        let before = evidence::trees(&self)?;
        evidence::write(&self.out.join("before.sha256"), before.join("\n") + "\n")?;
        self.close(&identity, &before, trace::run(&self))
    }

    /// `close` prints the error of a run once, ahead of the second read, and returns what stands behind it.
    fn close(
        &self,
        identity: &evidence::Identity,
        before: &[String; 2],
        ran: Result<trace::Stops, Fault>,
    ) -> Result<(), Fault> {
        let ran = ran.map_err(|why| eprintln!("{NAME}: {why}"));
        let closed = self.unchanged(before).and_then(|()| match &ran {
            Ok(stops) => self.judged(identity, stops),
            Err(()) => Ok(()),
        });
        if ran.is_ok() && closed.is_ok() {
            return Ok(());
        }
        both(closed, Err(REFUSED.into()))
    }

    fn judged(&self, identity: &evidence::Identity, stops: &trace::Stops) -> Result<(), Fault> {
        let recorded = evidence::text(&self.out.join("stdout"))
            .and_then(|output| evidence::record(&output, identity));
        let judged = match trace::judge(&self.out, stops) {
            Ok(()) if recorded.is_err() => Err("the trace itself passed its judgment".into()),
            judged => judged,
        };
        both(recorded, judged)
    }

    fn unchanged(&self, before: &[String; 2]) -> Result<(), Fault> {
        let after = evidence::trees(self)?;
        evidence::write(&self.out.join("after.sha256"), after.join("\n") + "\n")?;
        let mut changed = Vec::new();
        for (root, (before, after)) in [&self.checkout, &self.top]
            .into_iter()
            .zip(before.iter().zip(&after))
        {
            if before != after {
                changed.push(format!(
                    "the source tree {root:?} changed: before.sha256 holds {before}, after.sha256 \
                     {after}, and no digest of a single file is taken"
                ));
            }
        }
        // One directory can be both trees.
        changed.dedup();
        if changed.is_empty() {
            return Ok(());
        }
        Err(changed.join(&format!("\n{NAME}: ")).into())
    }
}
